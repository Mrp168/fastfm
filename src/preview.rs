use std::ffi::c_void;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

pub const WM_APP_PREVIEW_READY: u32 = 0x8000 + 47;

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_TEXT_LINES: usize = 120;
const MAX_LINE_CHARS: usize = 160;
const MAX_THUMB_DIM: u32 = 512;

const PIXEL_FORMAT_32BPP_ARGB: i32 = 0x0026_200A;
const IMAGE_LOCK_MODE_READ: u32 = 1;

#[repr(C)]
struct GdiplusStartupInput {
    gdiplus_version: u32,
    debug_event_callback: *const c_void,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[repr(C)]
struct GpRect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[repr(C)]
struct BitmapData {
    width: u32,
    height: u32,
    stride: i32,
    pixel_format: i32,
    scan0: *mut u8,
    reserved: usize,
}

#[link(name = "gdiplus")]
#[allow(non_snake_case)]
extern "system" {
    fn GdiplusStartup(
        token: *mut usize,
        input: *const GdiplusStartupInput,
        output: *mut c_void,
    ) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipCreateBitmapFromFile(filename: *const u16, bitmap: *mut *mut c_void) -> i32;
    fn GdipGetImageWidth(image: *mut c_void, width: *mut u32) -> i32;
    fn GdipGetImageHeight(image: *mut c_void, height: *mut u32) -> i32;
    fn GdipGetImageThumbnail(
        image: *mut c_void,
        thumbWidth: u32,
        thumbHeight: u32,
        thumbImage: *mut *mut c_void,
        callback: *const c_void,
        callbackData: *mut c_void,
    ) -> i32;
    fn GdipBitmapLockBits(
        bitmap: *mut c_void,
        rect: *const GpRect,
        flags: u32,
        format: i32,
        lockedBitmapData: *mut BitmapData,
    ) -> i32;
    fn GdipBitmapUnlockBits(bitmap: *mut c_void, lockedBitmapData: *mut BitmapData) -> i32;
    fn GdipDisposeImage(image: *mut c_void) -> i32;
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
}

#[derive(Clone)]
pub enum PreviewContent {
    Empty,
    Folder {
        item_count: usize,
        truncated: bool,
    },
    Text {
        lines: Vec<String>,
        truncated: bool,
    },
    Image {
        orig_w: u32,
        orig_h: u32,
        thumb_w: u32,
        thumb_h: u32,
        bgra: Vec<u8>,
    },
    Binary {
        ext: String,
    },
    Error(String),
}

#[allow(dead_code)]
#[derive(Clone)]
pub struct PreviewData {
    pub gen: u64,
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub content: PreviewContent,
}

impl Default for PreviewData {
    fn default() -> Self {
        Self {
            gen: 0,
            path: PathBuf::new(),
            name: String::new(),
            size: 0,
            is_dir: false,
            content: PreviewContent::Empty,
        }
    }
}

struct PreviewReq {
    gen: u64,
    path: PathBuf,
}

pub struct PreviewWorker {
    tx: mpsc::Sender<PreviewReq>,
    latest_gen: Arc<AtomicU64>,
    result: Arc<Mutex<Option<PreviewData>>>,
}

impl PreviewWorker {
    pub fn spawn(hwnd_raw: *mut c_void) -> Self {
        let (tx, rx) = mpsc::channel::<PreviewReq>();
        let latest_gen = Arc::new(AtomicU64::new(0));
        let result = Arc::new(Mutex::new(None));

        let gen_bg = Arc::clone(&latest_gen);
        let res_bg = Arc::clone(&result);
        let hwnd_addr = hwnd_raw as usize;

        thread::spawn(move || {
            let mut token: usize = 0;
            let input = GdiplusStartupInput {
                gdiplus_version: 1,
                debug_event_callback: std::ptr::null(),
                suppress_background_thread: 0,
                suppress_external_codecs: 0,
            };
            let gdip_ok = unsafe { GdiplusStartup(&mut token, &input, std::ptr::null_mut()) == 0 };

            while let Ok(mut req) = rx.recv() {
                // Coalesce burst selections so rapid arrow-key scrolling only decodes the final item
                while let Ok(newer) = rx.try_recv() {
                    req = newer;
                }
                if req.gen != gen_bg.load(Ordering::Acquire) {
                    continue;
                }
                let data = load_preview(&req.path, req.gen, gdip_ok);
                if req.gen != gen_bg.load(Ordering::Acquire) {
                    continue;
                }
                *res_bg.lock().unwrap() = Some(data);
                if hwnd_addr != 0 {
                    unsafe {
                        PostMessageW(hwnd_addr as *mut c_void, WM_APP_PREVIEW_READY, 0, 0);
                    }
                }
            }

            if gdip_ok && token != 0 {
                unsafe {
                    GdiplusShutdown(token);
                }
            }
        });

        Self {
            tx,
            latest_gen,
            result,
        }
    }

    pub fn request(&self, path: PathBuf) -> u64 {
        let g = self.latest_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self.tx.send(PreviewReq { gen: g, path });
        g
    }

    pub fn cancel(&self) {
        self.latest_gen.fetch_add(1, Ordering::AcqRel);
    }

    pub fn take_result(&self) -> Option<PreviewData> {
        self.result.lock().unwrap().take()
    }
}

fn is_image_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "tif" | "tiff" | "ico"
    )
}

fn load_preview(path: &Path, gen: u64, gdip_ok: bool) -> PreviewData {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());

    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) => {
            return PreviewData {
                gen,
                path: path.to_path_buf(),
                name,
                size: 0,
                is_dir: false,
                content: PreviewContent::Error(format!("Cannot access file: {e}")),
            };
        }
    };

    if meta.is_dir() {
        let mut count = 0usize;
        let mut truncated = false;
        if let Ok(rd) = fs::read_dir(path) {
            for _ in rd {
                count += 1;
                if count >= 5000 {
                    truncated = true;
                    break;
                }
            }
        }
        return PreviewData {
            gen,
            path: path.to_path_buf(),
            name,
            size: 0,
            is_dir: true,
            content: PreviewContent::Folder {
                item_count: count,
                truncated,
            },
        };
    }

    let size = meta.len();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();

    if gdip_ok && is_image_ext(&ext) {
        if let Some(img) = decode_image_gdip(path) {
            return PreviewData {
                gen,
                path: path.to_path_buf(),
                name,
                size,
                is_dir: false,
                content: img,
            };
        }
    }

    // Fast bounded read (<= 64 KB) for text/code detection
    let mut file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) => {
            return PreviewData {
                gen,
                path: path.to_path_buf(),
                name,
                size,
                is_dir: false,
                content: PreviewContent::Error(format!("Cannot open file: {e}")),
            };
        }
    };

    let to_read = (size as usize).min(MAX_TEXT_BYTES);
    let mut buf = vec![0u8; to_read];
    let n = match file.read(&mut buf) {
        Ok(n) => n,
        Err(e) => {
            return PreviewData {
                gen,
                path: path.to_path_buf(),
                name,
                size,
                is_dir: false,
                content: PreviewContent::Error(format!("Read failed: {e}")),
            };
        }
    };
    buf.truncate(n);

    if let Some(lines) = decode_text_preview(&buf) {
        let truncated = size > MAX_TEXT_BYTES as u64 || lines.len() >= MAX_TEXT_LINES;
        PreviewData {
            gen,
            path: path.to_path_buf(),
            name,
            size,
            is_dir: false,
            content: PreviewContent::Text { lines, truncated },
        }
    } else {
        PreviewData {
            gen,
            path: path.to_path_buf(),
            name,
            size,
            is_dir: false,
            content: PreviewContent::Binary { ext },
        }
    }
}

fn decode_text_preview(buf: &[u8]) -> Option<Vec<String>> {
    if buf.is_empty() {
        return Some(vec!["(empty file)".into()]);
    }

    // UTF-16LE BOM check
    let text = if buf.len() >= 2 && buf[0] == 0xFF && buf[1] == 0xFE {
        let u16s: Vec<u16> = buf[2..]
            .as_chunks::<2>().0.iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&u16s)
    } else {
        // Reject binary files containing NUL or high control-byte ratio
        let sample = &buf[..buf.len().min(4096)];
        if sample.contains(&0) {
            return None;
        }
        let bad = sample
            .iter()
            .filter(|&&b| b < 0x09 || (b > 0x0D && b < 0x20))
            .count();
        if bad * 20 > sample.len() {
            return None;
        }
        let body = buf.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(buf);
        String::from_utf8_lossy(body).into_owned()
    };

    let mut lines = Vec::with_capacity(MAX_TEXT_LINES.min(64));
    for raw in text.lines().take(MAX_TEXT_LINES) {
        let clean = raw.replace('\t', "    ");
        if clean.chars().count() > MAX_LINE_CHARS {
            let mut s: String = clean.chars().take(MAX_LINE_CHARS).collect();
            s.push_str("...");
            lines.push(s);
        } else {
            lines.push(clean);
        }
    }
    Some(lines)
}

fn decode_image_gdip(path: &Path) -> Option<PreviewContent> {
    let mut wide: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
    wide.push(0);

    unsafe {
        let mut bmp: *mut c_void = std::ptr::null_mut();
        if GdipCreateBitmapFromFile(wide.as_ptr(), &mut bmp) != 0 || bmp.is_null() {
            return None;
        }

        let mut orig_w = 0u32;
        let mut orig_h = 0u32;
        if GdipGetImageWidth(bmp, &mut orig_w) != 0
            || GdipGetImageHeight(bmp, &mut orig_h) != 0
            || orig_w == 0
            || orig_h == 0
        {
            GdipDisposeImage(bmp);
            return None;
        }

        let (tw, th) = if orig_w > MAX_THUMB_DIM || orig_h > MAX_THUMB_DIM {
            if orig_w >= orig_h {
                let h = ((orig_h as u64 * MAX_THUMB_DIM as u64) / orig_w as u64).max(1) as u32;
                (MAX_THUMB_DIM, h)
            } else {
                let w = ((orig_w as u64 * MAX_THUMB_DIM as u64) / orig_h as u64).max(1) as u32;
                (w, MAX_THUMB_DIM)
            }
        } else {
            (orig_w, orig_h)
        };

        let mut target_bmp = bmp;
        let mut thumb_bmp: *mut c_void = std::ptr::null_mut();
        if (tw != orig_w || th != orig_h)
            && GdipGetImageThumbnail(
                bmp,
                tw,
                th,
                &mut thumb_bmp,
                std::ptr::null(),
                std::ptr::null_mut(),
            ) == 0
                && !thumb_bmp.is_null()
            {
                target_bmp = thumb_bmp;
            }

        let mut bw = 0u32;
        let mut bh = 0u32;
        let _ = GdipGetImageWidth(target_bmp, &mut bw);
        let _ = GdipGetImageHeight(target_bmp, &mut bh);

        let rect = GpRect {
            x: 0,
            y: 0,
            width: bw as i32,
            height: bh as i32,
        };
        let mut bd = BitmapData {
            width: 0,
            height: 0,
            stride: 0,
            pixel_format: 0,
            scan0: std::ptr::null_mut(),
            reserved: 0,
        };

        let locked = GdipBitmapLockBits(
            target_bmp,
            &rect,
            IMAGE_LOCK_MODE_READ,
            PIXEL_FORMAT_32BPP_ARGB,
            &mut bd,
        );

        let out = if locked == 0 && !bd.scan0.is_null() && bw > 0 && bh > 0 {
            let row_bytes = (bw as usize) * 4;
            let mut bgra = vec![0u8; row_bytes * (bh as usize)];
            let stride = bd.stride;
            for y in 0..(bh as usize) {
                let src_ptr = if stride >= 0 {
                    bd.scan0.add(y * (stride as usize))
                } else {
                    bd.scan0.offset((y as isize) * (stride as isize))
                };
                std::ptr::copy_nonoverlapping(src_ptr, bgra.as_mut_ptr().add(y * row_bytes), row_bytes);
            }
            GdipBitmapUnlockBits(target_bmp, &mut bd);
            Some(PreviewContent::Image {
                orig_w,
                orig_h,
                thumb_w: bw,
                thumb_h: bh,
                bgra,
            })
        } else {
            None
        };

        if !thumb_bmp.is_null() {
            GdipDisposeImage(thumb_bmp);
        }
        GdipDisposeImage(bmp);
        out
    }
}

pub fn run_preview_self_test() -> (bool, String) {
    let tmp = std::env::temp_dir().join(format!("fastfm_prev_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::create_dir_all(&tmp);

    let txt = tmp.join("sample.rs");
    let _ = fs::write(&txt, "fn main() {\n    println!(\"fastfm\");\n}\n");
    let bin = tmp.join("blob.bin");
    let _ = fs::write(&bin, [0u8, 1, 2, 3, 255, 0, 9]);

    let p_txt = load_preview(&txt, 1, false);
    let p_bin = load_preview(&bin, 2, false);
    let p_dir = load_preview(&tmp, 3, false);

    let _ = fs::remove_dir_all(&tmp);

    let txt_ok = matches!(p_txt.content, PreviewContent::Text { ref lines, .. } if lines.len() == 3);
    let bin_ok = matches!(p_bin.content, PreviewContent::Binary { .. });
    let dir_ok = matches!(p_dir.content, PreviewContent::Folder { item_count: 2, .. });

    let ok = txt_ok && bin_ok && dir_ok;
    (
        ok,
        format!("text={txt_ok} | binary={bin_ok} | folder={dir_ok}"),
    )
}

#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct DrawRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "gdi32")]
#[allow(non_snake_case)]
extern "system" {
    fn SetStretchBltMode(hdc: *mut c_void, mode: i32) -> i32;
    fn StretchDIBits(
        hdc: *mut c_void,
        xDest: i32,
        yDest: i32,
        DestWidth: i32,
        DestHeight: i32,
        xSrc: i32,
        ySrc: i32,
        SrcWidth: i32,
        SrcHeight: i32,
        lpBits: *const c_void,
        lpbmi: *const BitmapInfoHeader,
        iUsage: u32,
        rop: u32,
    ) -> i32;
    fn MoveToEx(hdc: *mut c_void, x: i32, y: i32, lppt: *mut c_void) -> i32;
    fn LineTo(hdc: *mut c_void, x: i32, y: i32) -> i32;
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn DrawTextW(
        hdc: *mut c_void,
        lpchText: *const u16,
        cchText: i32,
        lprc: *mut DrawRect,
        format: u32,
    ) -> i32;
}

pub unsafe fn draw_divider_line(dc: *mut c_void, x: i32, y0: i32, y1: i32) {
    MoveToEx(dc, x, y0, std::ptr::null_mut());
    LineTo(dc, x, y1);
}

pub unsafe fn draw_clipped_text(dc: *mut c_void, text: &str, l: i32, t: i32, r: i32, b: i32) {
    if r <= l || b <= t {
        return;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut rc = DrawRect {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    // DT_LEFT | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS
    DrawTextW(dc, wide.as_ptr(), wide.len() as i32, &mut rc, 0x0000_8820);
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn blit_bgra_to_dc(
    dc: *mut c_void,
    dst_x: i32,
    dst_y: i32,
    dst_w: i32,
    dst_h: i32,
    src_w: u32,
    src_h: u32,
    bgra: &[u8],
) {
    if dst_w <= 0 || dst_h <= 0 || src_w == 0 || src_h == 0 || bgra.is_empty() {
        return;
    }
    let bmi = BitmapInfoHeader {
        bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
        bi_width: src_w as i32,
        bi_height: -(src_h as i32), // top-down DIB
        bi_planes: 1,
        bi_bit_count: 32,
        bi_compression: 0, // BI_RGB
        bi_size_image: 0,
        bi_x_pels_per_meter: 0,
        bi_y_pels_per_meter: 0,
        bi_clr_used: 0,
        bi_clr_important: 0,
    };
    SetStretchBltMode(dc, 4); // HALFTONE
    StretchDIBits(
        dc,
        dst_x,
        dst_y,
        dst_w,
        dst_h,
        0,
        0,
        src_w as i32,
        src_h as i32,
        bgra.as_ptr() as *const c_void,
        &bmi,
        0,          // DIB_RGB_COLORS
        0x00CC_0020 // SRCCOPY
    );
}


#[repr(C)]
struct Pt {
    x: i32,
    y: i32,
}

#[link(name = "gdi32")]
#[allow(non_snake_case)]
extern "system" {
    fn GetStockObject(i: i32) -> *mut c_void;
    fn SetDCBrushColor(hdc: *mut c_void, color: u32) -> u32;
    fn SetDCPenColor(hdc: *mut c_void, color: u32) -> u32;
    fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
    fn RoundRect(
        hdc: *mut c_void,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
}

#[link(name = "user32")]
#[allow(non_snake_case)]
extern "system" {
    fn ScreenToClient(hwnd: *mut c_void, lpPoint: *mut Pt) -> i32;
}

pub fn screen_x_to_client_x(hwnd: *mut c_void, screen_x: i32) -> i32 {
    let mut pt = Pt { x: screen_x, y: 0 };
    unsafe {
        ScreenToClient(hwnd, &mut pt);
    }
    pt.x
}

/// Draws a rounded floating panel using stock DC_BRUSH / DC_PEN (+0 GDI handles).
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_quicklook_box(
    dc: *mut c_void,
    l: i32,
    t: i32,
    r: i32,
    b: i32,
    bg_color: u32,
    border_color: u32,
    radius: i32,
) {
    let dc_brush = GetStockObject(18); // DC_BRUSH
    let dc_pen = GetStockObject(19);   // DC_PEN
    let old_b = SelectObject(dc, dc_brush);
    let old_p = SelectObject(dc, dc_pen);
    SetDCBrushColor(dc, bg_color);
    SetDCPenColor(dc, border_color);
    RoundRect(dc, l, t, r, b, radius, radius);
    SelectObject(dc, old_b);
    SelectObject(dc, old_p);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_preview_engine() {
        let (ok, detail) = run_preview_self_test();
        assert!(ok, "preview self-test failed: {detail}");
    }
}
