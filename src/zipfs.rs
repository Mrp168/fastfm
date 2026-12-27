use crate::model::{DirListing, FILE_ATTRIBUTE_DIRECTORY};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;

#[link(name = "kernel32")]
#[allow(non_snake_case)]
extern "system" {
    fn GetFileAttributesW(lpFileName: *const u16) -> u32;
}

#[derive(Clone, Debug)]
pub struct ZipLocation {
    pub archive: PathBuf,
    pub inner_dir: String, // normalized '/' separators, trailing '/' if non-empty
}

pub struct ZipEntryMeta {
    pub full_path: String,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub method: u16,
    pub local_header_offset: u64,
    pub dos_time: u16,
    pub dos_date: u16,
    pub is_dir: bool,
}

pub struct ZipIndex {
    pub archive: PathBuf,
    pub file_len: u64,
    pub entries: Vec<ZipEntryMeta>,
}

#[derive(Default)]
pub struct ZipCache {
    cached: Option<ZipIndex>,
}

#[inline]
pub fn is_zip_file_name(name: &[u16]) -> bool {
    if name.len() < 5 {
        return false;
    }
    let tail = &name[name.len() - 4..];
    tail[0] == b'.' as u16
        && (tail[1] | 32) == b'z' as u16
        && (tail[2] | 32) == b'i' as u16
        && (tail[3] | 32) == b'p' as u16
}

fn contains_zip_ci(bytes: &[u8]) -> bool {
    if bytes.len() < 4 {
        return false;
    }
    for w in bytes.windows(4) {
        if w[0] == b'.'
            && w[1].eq_ignore_ascii_case(&b'z')
            && w[2].eq_ignore_ascii_case(&b'i')
            && w[3].eq_ignore_ascii_case(&b'p')
        {
            return true;
        }
    }
    false
}

fn is_existing_regular_file(p: &Path) -> bool {
    let w: Vec<u16> = p
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let a = unsafe { GetFileAttributesW(w.as_ptr()) };
    a != INVALID_FILE_ATTRIBUTES && (a & FILE_ATTRIBUTE_DIRECTORY) == 0
}

// Fast O(1)-ns check for normal paths; detects `C:\dir\foo.zip` and `C:\dir\foo.zip\sub\path`
pub fn parse_zip_path(path: &Path) -> Option<ZipLocation> {
    let s = path.to_string_lossy();
    let bytes = s.as_bytes();
    if !contains_zip_ci(bytes) {
        return None;
    }

    let mut i = 0;
    while i + 4 <= bytes.len() {
        if bytes[i] == b'.'
            && bytes[i + 1].eq_ignore_ascii_case(&b'z')
            && bytes[i + 2].eq_ignore_ascii_case(&b'i')
            && bytes[i + 3].eq_ignore_ascii_case(&b'p')
        {
            let end = i + 4;
            let at_boundary = end == bytes.len() || bytes[end] == b'\\' || bytes[end] == b'/';
            if at_boundary {
                let candidate = PathBuf::from(&s[..end]);
                if is_existing_regular_file(&candidate) {
                    let rest = s[end..].replace('\\', "/");
                    let trimmed = rest.trim_matches('/');
                    let inner_dir = if trimmed.is_empty() {
                        String::new()
                    } else {
                        format!("{trimmed}/")
                    };
                    return Some(ZipLocation {
                        archive: candidate,
                        inner_dir,
                    });
                }
            }
        }
        i += 1;
    }
    None
}

#[inline]
fn rd_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[inline]
fn rd_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[inline]
fn rd_u64(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off], b[off + 1], b[off + 2], b[off + 3], b[off + 4], b[off + 5], b[off + 6], b[off + 7],
    ])
}

impl ZipIndex {
    pub fn load(archive: &Path) -> Result<Self, String> {
        let mut f = File::open(archive).map_err(|e| format!("Open zip failed: {e}"))?;
        let file_len = f.metadata().map_err(|e| e.to_string())?.len();
        if file_len < 22 {
            return Err("Not a valid ZIP archive (too small)".into());
        }

        let tail_len = file_len.min(65_557) as usize;
        let tail_start = file_len - tail_len as u64;
        f.seek(SeekFrom::Start(tail_start))
            .map_err(|e| e.to_string())?;
        let mut tail = vec![0u8; tail_len];
        f.read_exact(&mut tail).map_err(|e| e.to_string())?;

        // Scan backwards for End of Central Directory signature 0x06054b50
        let mut eocd_pos = None;
        let mut pos = tail_len - 22;
        loop {
            if rd_u32(&tail, pos) == 0x0605_4b50 {
                let comment_len = rd_u16(&tail, pos + 20) as usize;
                if pos + 22 + comment_len == tail_len {
                    eocd_pos = Some(pos);
                    break;
                }
            }
            if pos == 0 {
                break;
            }
            pos -= 1;
        }
        let eocd_rel = eocd_pos.ok_or_else(|| "ZIP Central Directory not found".to_string())?;
        let eocd_abs = tail_start + eocd_rel as u64;

        let mut total_entries = rd_u16(&tail, eocd_rel + 10) as u64;
        let mut cd_size = rd_u32(&tail, eocd_rel + 12) as u64;
        let mut cd_offset = rd_u32(&tail, eocd_rel + 16) as u64;

        // Handle ZIP64 EOCD Locator if present
        if (total_entries == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF)
            && eocd_abs >= 20
        {
            f.seek(SeekFrom::Start(eocd_abs - 20))
                .map_err(|e| e.to_string())?;
            let mut loc = [0u8; 20];
            if f.read_exact(&mut loc).is_ok() && rd_u32(&loc, 0) == 0x0706_4b50 {
                let z64_off = rd_u64(&loc, 8);
                if z64_off + 56 <= file_len {
                    f.seek(SeekFrom::Start(z64_off))
                        .map_err(|e| e.to_string())?;
                    let mut z64 = [0u8; 56];
                    if f.read_exact(&mut z64).is_ok() && rd_u32(&z64, 0) == 0x0606_4b50 {
                        total_entries = rd_u64(&z64, 32);
                        cd_size = rd_u64(&z64, 40);
                        cd_offset = rd_u64(&z64, 48);
                    }
                }
            }
        }

        if cd_offset.saturating_add(cd_size) > file_len || cd_size > 256 * 1024 * 1024 {
            return Err("Invalid ZIP Central Directory bounds".into());
        }

        f.seek(SeekFrom::Start(cd_offset))
            .map_err(|e| e.to_string())?;
        let mut cd = vec![0u8; cd_size as usize];
        f.read_exact(&mut cd).map_err(|e| e.to_string())?;

        let mut entries = Vec::with_capacity((total_entries as usize).min(200_000));
        let mut off = 0usize;
        while off + 46 <= cd.len() {
            if rd_u32(&cd, off) != 0x0201_4b50 {
                break;
            }
            let method = rd_u16(&cd, off + 10);
            let dos_time = rd_u16(&cd, off + 12);
            let dos_date = rd_u16(&cd, off + 14);
            let mut comp_size = rd_u32(&cd, off + 20) as u64;
            let mut uncomp_size = rd_u32(&cd, off + 24) as u64;
            let name_len = rd_u16(&cd, off + 28) as usize;
            let extra_len = rd_u16(&cd, off + 30) as usize;
            let comment_len = rd_u16(&cd, off + 32) as usize;
            let mut local_off = rd_u32(&cd, off + 42) as u64;

            let name_start = off + 46;
            let extra_start = name_start + name_len;
            let next_off = extra_start + extra_len + comment_len;
            if next_off > cd.len() {
                break;
            }

            if comp_size == 0xFFFF_FFFF || uncomp_size == 0xFFFF_FFFF || local_off == 0xFFFF_FFFF {
                let extra = &cd[extra_start..extra_start + extra_len];
                let mut ep = 0usize;
                while ep + 4 <= extra.len() {
                    let hdr_id = rd_u16(extra, ep);
                    let data_sz = rd_u16(extra, ep + 2) as usize;
                    ep += 4;
                    if ep + data_sz > extra.len() {
                        break;
                    }
                    if hdr_id == 0x0001 {
                        let mut p = ep;
                        if uncomp_size == 0xFFFF_FFFF && p + 8 <= ep + data_sz {
                            uncomp_size = rd_u64(extra, p);
                            p += 8;
                        }
                        if comp_size == 0xFFFF_FFFF && p + 8 <= ep + data_sz {
                            comp_size = rd_u64(extra, p);
                            p += 8;
                        }
                        if local_off == 0xFFFF_FFFF && p + 8 <= ep + data_sz {
                            local_off = rd_u64(extra, p);
                        }
                    }
                    ep += data_sz;
                }
            }

            let raw_name = String::from_utf8_lossy(&cd[name_start..extra_start]).replace('\\', "/");
            let is_dir = raw_name.ends_with('/');
            let full_path = raw_name.trim_matches('/').to_string();
            if !full_path.is_empty() {
                entries.push(ZipEntryMeta {
                    full_path,
                    compressed_size: comp_size,
                    uncompressed_size: uncomp_size,
                    method,
                    local_header_offset: local_off,
                    dos_time,
                    dos_date,
                    is_dir,
                });
            }

            off = next_off;
        }

        Ok(Self {
            archive: archive.to_path_buf(),
            file_len,
            entries,
        })
    }
}

impl ZipCache {
    pub fn list_into(&mut self, loc: &ZipLocation, out: &mut DirListing) -> Result<u64, String> {
        out.clear();
        let file_len = fs::metadata(&loc.archive)
            .map_err(|e| format!("Cannot read archive: {e}"))?
            .len();

        let need_reload = match &self.cached {
            Some(idx) => idx.archive != loc.archive || idx.file_len != file_len,
            None => true,
        };
        if need_reload {
            self.cached = Some(ZipIndex::load(&loc.archive)?);
        }

        let idx = self.cached.as_ref().unwrap();
        let prefix = loc.inner_dir.as_str();
        let mut seen_dirs: HashSet<String> = HashSet::new();
        let mut name_buf: Vec<u16> = Vec::with_capacity(128);

        for e in &idx.entries {
            if !e.full_path.starts_with(prefix) {
                continue;
            }
            let rel = &e.full_path[prefix.len()..];
            if rel.is_empty() {
                continue;
            }

            let ft = dos_to_filetime(e.dos_date, e.dos_time);
            if let Some(slash) = rel.find('/') {
                let dir_name = &rel[..slash];
                if !dir_name.is_empty() && seen_dirs.insert(dir_name.to_ascii_lowercase()) {
                    name_buf.clear();
                    name_buf.extend(dir_name.encode_utf16());
                    out.push(&name_buf, 0, ft, FILE_ATTRIBUTE_DIRECTORY);
                }
            } else if e.is_dir {
                if seen_dirs.insert(rel.to_ascii_lowercase()) {
                    name_buf.clear();
                    name_buf.extend(rel.encode_utf16());
                    out.push(&name_buf, 0, ft, FILE_ATTRIBUTE_DIRECTORY);
                }
            } else {
                name_buf.clear();
                name_buf.extend(rel.encode_utf16());
                out.push(&name_buf, e.uncompressed_size, ft, 0);
            }
        }

        Ok(if need_reload { 1 } else { 0 })
    }
}

fn dos_to_filetime(dos_date: u16, dos_time: u16) -> i64 {
    if dos_date == 0 {
        return 0;
    }
    let y = 1980 + ((dos_date >> 9) & 0x7F) as i64;
    let m = ((dos_date >> 5) & 0x0F).clamp(1, 12) as i64;
    let d = (dos_date & 0x1F).clamp(1, 31) as i64;
    let hour = ((dos_time >> 11) & 0x1F).min(23) as i64;
    let min = ((dos_time >> 5) & 0x3F).min(59) as i64;
    let sec = ((dos_time & 0x1F) * 2).min(59) as i64;

    // Howard Hinnant days_from_civil
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = (y_adj - era * 400) as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) as u64 + 2) / 5 + (d as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let unix_days = era * 146_097 + doe as i64 - 719_468;
    let unix_secs = unix_days * 86_400 + hour * 3600 + min * 60 + sec;
    (unix_secs + 11_644_473_600) * 10_000_000
}

fn read_entry_data(f: &mut File, e: &ZipEntryMeta) -> Result<Vec<u8>, String> {
    f.seek(SeekFrom::Start(e.local_header_offset))
        .map_err(|err| err.to_string())?;
    let mut lfh = [0u8; 30];
    f.read_exact(&mut lfh).map_err(|err| err.to_string())?;
    if rd_u32(&lfh, 0) != 0x0403_4b50 {
        return Err("Corrupt ZIP local file header".into());
    }
    let name_len = rd_u16(&lfh, 26) as u64;
    let extra_len = rd_u16(&lfh, 28) as u64;
    f.seek(SeekFrom::Current((name_len + extra_len) as i64))
        .map_err(|err| err.to_string())?;

    let mut comp = vec![0u8; e.compressed_size as usize];
    f.read_exact(&mut comp).map_err(|err| err.to_string())?;

    match e.method {
        0 => Ok(comp),
        8 => inflate_raw(&comp, e.uncompressed_size as usize),
        m => Err(format!("Unsupported ZIP compression method ({m})")),
    }
}

pub fn extract_to_temp(archive: &Path, inner_file: &str) -> Result<PathBuf, String> {
    let idx = ZipIndex::load(archive)?;
    let target = inner_file.trim_matches('/');
    let entry = idx
        .entries
        .iter()
        .find(|e| !e.is_dir && e.full_path.eq_ignore_ascii_case(target))
        .ok_or_else(|| format!("Entry not found in ZIP: {target}"))?;

    let mut f = File::open(archive).map_err(|e| e.to_string())?;
    let data = read_entry_data(&mut f, entry)?;

    let temp_dir = std::env::temp_dir().join("fastfm_zip_preview");
    fs::create_dir_all(&temp_dir).map_err(|e| e.to_string())?;
    let file_name = target.rsplit('/').next().unwrap_or("extracted.bin");
    let out_path = temp_dir.join(file_name);
    fs::write(&out_path, &data).map_err(|e| e.to_string())?;
    Ok(out_path)
}

fn safe_rel_path(rel: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            return None;
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

pub fn extract_archive_entries(
    archive: &Path,
    inner_prefix: &str,
    dest_dir: &Path,
) -> Result<(u64, u64), String> {
    let idx = ZipIndex::load(archive)?;
    let mut f = File::open(archive).map_err(|e| e.to_string())?;
    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;

    let prefix = inner_prefix.trim_matches('/');
    let prefix_slash = if prefix.is_empty() {
        String::new()
    } else {
        format!("{prefix}/")
    };

    let mut files = 0u64;
    let mut bytes = 0u64;

    for e in &idx.entries {
        let rel = if prefix.is_empty() {
            e.full_path.as_str()
        } else if e.full_path.eq_ignore_ascii_case(prefix) {
            e.full_path.rsplit('/').next().unwrap_or(&e.full_path)
        } else if e.full_path.starts_with(&prefix_slash) {
            let parent_trim = prefix.rfind('/').map(|i| i + 1).unwrap_or(0);
            &e.full_path[parent_trim..]
        } else {
            continue;
        };

        let Some(safe_rel) = safe_rel_path(rel) else {
            continue;
        };
        let target = dest_dir.join(safe_rel);
        if e.is_dir {
            fs::create_dir_all(&target).map_err(|err| err.to_string())?;
        } else {
            if let Some(p) = target.parent() {
                fs::create_dir_all(p).map_err(|err| err.to_string())?;
            }
            let data = read_entry_data(&mut f, e)?;
            fs::write(&target, &data).map_err(|err| err.to_string())?;
            files += 1;
            bytes += data.len() as u64;
        }
    }

    Ok((files, bytes))
}

// --- Pure-Rust RFC 1951 Raw Deflate Inflater (0 external crates) ---

struct BitReader<'a> {
    src: &'a [u8],
    pos: usize,
    buf: u64,
    cnt: u32,
}

impl<'a> BitReader<'a> {
    fn new(src: &'a [u8]) -> Self {
        Self {
            src,
            pos: 0,
            buf: 0,
            cnt: 0,
        }
    }

    #[inline]
    fn refill(&mut self) {
        while self.cnt <= 56 && self.pos < self.src.len() {
            self.buf |= (self.src[self.pos] as u64) << self.cnt;
            self.pos += 1;
            self.cnt += 8;
        }
    }

    #[inline]
    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        if self.cnt < n {
            self.refill();
            if self.cnt < n {
                return Err("Unexpected EOF in Deflate stream".into());
            }
        }
        let val = (self.buf & ((1u64 << n) - 1)) as u32;
        self.buf >>= n;
        self.cnt -= n;
        Ok(val)
    }

    fn align_to_byte(&mut self) {
        let drop = self.cnt & 7;
        self.buf >>= drop;
        self.cnt -= drop;
        let extra_bytes = (self.cnt / 8) as usize;
        self.pos -= extra_bytes;
        self.buf = 0;
        self.cnt = 0;
    }

    fn read_aligned_bytes(&mut self, len: usize) -> Result<&'a [u8], String> {
        if self.pos + len > self.src.len() {
            return Err("Truncated stored Deflate block".into());
        }
        let s = &self.src[self.pos..self.pos + len];
        self.pos += len;
        Ok(s)
    }
}

struct HuffTable {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTable {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if l as usize >= 16 {
                return Err("Invalid Huffman code length".into());
            }
            if l > 0 {
                counts[l as usize] += 1;
            }
        }
        let mut offs = [0u16; 16];
        for len in 1..15 {
            offs[len + 1] = offs[len] + counts[len];
        }
        let total = (offs[15] + counts[15]) as usize;
        let mut symbols = vec![0u16; total];
        for (sym, &l) in lengths.iter().enumerate() {
            if l > 0 {
                let idx = offs[l as usize] as usize;
                symbols[idx] = sym as u16;
                offs[l as usize] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    #[inline]
    fn decode(&self, br: &mut BitReader) -> Result<u16, String> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..=15 {
            code |= br.read_bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("Invalid Huffman code in Deflate stream".into())
    }
}

fn inflate_raw(src: &[u8], expected_len: usize) -> Result<Vec<u8>, String> {
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u32; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u32; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];

    let mut br = BitReader::new(src);
    let mut out = Vec::with_capacity(expected_len.min(64 * 1024 * 1024));

    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;

        match btype {
            0 => {
                br.align_to_byte();
                let hdr = br.read_aligned_bytes(4)?;
                let len = u16::from_le_bytes([hdr[0], hdr[1]]);
                let nlen = u16::from_le_bytes([hdr[2], hdr[3]]);
                if len != !nlen {
                    return Err("Stored Deflate block length mismatch".into());
                }
                let raw = br.read_aligned_bytes(len as usize)?;
                out.extend_from_slice(raw);
            }
            1 | 2 => {
                let (lit_tbl, dist_tbl) = if btype == 1 {
                    let mut ll = [0u8; 288];
                    ll[0..=143].fill(8);
                    ll[144..=255].fill(9);
                    ll[256..=279].fill(7);
                    ll[280..=287].fill(8);
                    let dl = [5u8; 32];
                    (HuffTable::from_lengths(&ll)?, HuffTable::from_lengths(&dl)?)
                } else {
                    let hlit = br.read_bits(5)? as usize + 257;
                    let hdist = br.read_bits(5)? as usize + 1;
                    let hclen = br.read_bits(4)? as usize + 4;
                    let mut cl_lens = [0u8; 19];
                    for i in 0..hclen {
                        cl_lens[CL_ORDER[i]] = br.read_bits(3)? as u8;
                    }
                    let cl_tbl = HuffTable::from_lengths(&cl_lens)?;
                    let total = hlit + hdist;
                    let mut lengths = Vec::with_capacity(total);
                    while lengths.len() < total {
                        let sym = cl_tbl.decode(&mut br)?;
                        match sym {
                            0..=15 => lengths.push(sym as u8),
                            16 => {
                                let prev = *lengths
                                    .last()
                                    .ok_or_else(|| "Invalid repeat in Deflate header".to_string())?;
                                let rep = br.read_bits(2)? as usize + 3;
                                lengths.resize((lengths.len() + rep).min(total), prev);
                            }
                            17 => {
                                let rep = br.read_bits(3)? as usize + 3;
                                lengths.resize((lengths.len() + rep).min(total), 0);
                            }
                            18 => {
                                let rep = br.read_bits(7)? as usize + 11;
                                lengths.resize((lengths.len() + rep).min(total), 0);
                            }
                            _ => return Err("Bad code-length symbol".into()),
                        }
                    }
                    (
                        HuffTable::from_lengths(&lengths[..hlit])?,
                        HuffTable::from_lengths(&lengths[hlit..hlit + hdist])?,
                    )
                };

                loop {
                    let sym = lit_tbl.decode(&mut br)? as usize;
                    if sym < 256 {
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else if sym <= 285 {
                        let li = sym - 257;
                        let length = LEN_BASE[li] as usize + br.read_bits(LEN_EXTRA[li])? as usize;
                        let di = dist_tbl.decode(&mut br)? as usize;
                        if di >= 30 {
                            return Err("Invalid Deflate distance symbol".into());
                        }
                        let dist = DIST_BASE[di] as usize + br.read_bits(DIST_EXTRA[di])? as usize;
                        if dist == 0 || dist > out.len() {
                            return Err("Deflate distance out of range".into());
                        }
                        for _ in 0..length {
                            let b = out[out.len() - dist];
                            out.push(b);
                        }
                    } else {
                        return Err("Invalid Deflate literal/length symbol".into());
                    }
                }
            }
            _ => return Err("Invalid Deflate block type".into()),
        }

        if bfinal != 0 {
            break;
        }
    }

    Ok(out)
}
