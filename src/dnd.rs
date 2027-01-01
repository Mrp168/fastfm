use crate::model::DirListing;
use std::cell::Cell;
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

pub const WM_APP_INIT_DND: u32 = 0x8000 + 6;

const S_OK: i32 = 0;
const S_FALSE: i32 = 1;
const E_NOTIMPL: i32 = 0x8000_4001u32 as i32;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const E_OUTOFMEMORY: i32 = 0x8007_000Eu32 as i32;
const DV_E_FORMATETC: i32 = 0x8004_0064u32 as i32;
const OLE_E_ADVISENOTSUPPORTED: i32 = 0x8004_0003u32 as i32;

const DRAGDROP_S_DROP: i32 = 0x0004_0100;
const DRAGDROP_S_CANCEL: i32 = 0x0004_0101;
const DRAGDROP_S_USEDEFAULTCURSORS: i32 = 0x0004_0102;
const DATA_S_SAMEFORMATETC: i32 = 0x0004_0130;

const CF_HDROP: u16 = 15;
const DVASPECT_CONTENT: u32 = 1;
const TYMED_HGLOBAL: u32 = 1;
const DATADIR_GET: u32 = 1;
const GMEM_MOVEABLE: u32 = 0x0002;
const MK_LBUTTON: u32 = 0x0001;
const MK_RBUTTON: u32 = 0x0002;

pub const MK_SHIFT: u32 = 0x0004;
pub const MK_CONTROL: u32 = 0x0008;

pub const DROPEFFECT_NONE: u32 = 0;
pub const DROPEFFECT_COPY: u32 = 1;
pub const DROPEFFECT_MOVE: u32 = 2;
pub const DROPEFFECT_LINK: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_IUNKNOWN: Guid = Guid {
    data1: 0x0000_0000,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
const IID_IDROPSOURCE: Guid = Guid {
    data1: 0x0000_0121,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
const IID_IDROPTARGET: Guid = Guid {
    data1: 0x0000_0122,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
const IID_IDATAOBJECT: Guid = Guid {
    data1: 0x0000_010E,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};
const IID_IENUMFORMATETC: Guid = Guid {
    data1: 0x0000_0103,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PointL {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
struct DropFiles {
    p_files: u32,
    pt_x: i32,
    pt_y: i32,
    f_nc: i32,
    f_wide: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FormatEtc {
    cf_format: u16,
    ptd: *mut c_void,
    dw_aspect: u32,
    lindex: i32,
    tymed: u32,
}

#[repr(C)]
struct StgMedium {
    tymed: u32,
    data: *mut c_void,
    p_unk_for_release: *mut c_void,
}

#[link(name = "kernel32")]
#[allow(non_snake_case)]
extern "system" {
    fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut c_void;
    fn GlobalFree(hMem: *mut c_void) -> *mut c_void;
    fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hMem: *mut c_void) -> i32;
    fn GlobalSize(hMem: *mut c_void) -> usize;
}

#[link(name = "ole32")]
#[allow(non_snake_case)]
extern "system" {
    fn OleInitialize(pvReserved: *mut c_void) -> i32;
    fn DoDragDrop(
        pDataObj: *mut c_void,
        pDropSource: *mut c_void,
        dwOKEffects: u32,
        pdwEffect: *mut u32,
    ) -> i32;
    fn RegisterDragDrop(hwnd: *mut c_void, pDropTarget: *mut c_void) -> i32;
    fn RevokeDragDrop(hwnd: *mut c_void) -> i32;
    fn ReleaseStgMedium(pmedium: *mut StgMedium);
}

thread_local! {
    static OLE_READY: Cell<bool> = const { Cell::new(false) };
}

pub fn ensure_ole_init() -> Result<(), i32> {
    OLE_READY.with(|flag| {
        if flag.get() {
            return Ok(());
        }
        let hr = unsafe { OleInitialize(std::ptr::null_mut()) };
        if hr >= 0 {
            flag.set(true);
            Ok(())
        } else {
            Err(hr)
        }
    })
}

pub enum DragOutcome {
    Dropped(u32),
    Cancelled,
    Error(i32),
}

pub fn build_hdrop_wide_from_listing(
    dir_utf16: &[u16],
    listing: &DirListing,
    indices: &[u32],
) -> Vec<u16> {
    let need_sep = !dir_utf16.ends_with(&[b'\\' as u16]) && !dir_utf16.ends_with(&[b'/' as u16]);
    let prefix_len = dir_utf16.len() + if need_sep { 1 } else { 0 };
    let mut total_u16 = 1usize;
    for &idx in indices {
        total_u16 += prefix_len + listing.spans[idx as usize].len as usize + 1;
    }

    let mut out = Vec::with_capacity(total_u16);
    for &idx in indices {
        out.extend_from_slice(dir_utf16);
        if need_sep {
            out.push(b'\\' as u16);
        }
        out.extend_from_slice(listing.name_of(idx));
        out.push(0);
    }
    out.push(0);
    out
}

// --- COM IDropSource ---

#[repr(C)]
struct DropSourceVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    query_continue_drag: unsafe extern "system" fn(*mut c_void, i32, u32) -> i32,
    give_feedback: unsafe extern "system" fn(*mut c_void, u32) -> i32,
}

#[repr(C)]
struct DropSource {
    vtbl: &'static DropSourceVtbl,
    ref_count: AtomicU32,
}

static DROP_SOURCE_VTBL: DropSourceVtbl = DropSourceVtbl {
    query_interface: ds_qi,
    add_ref: ds_add_ref,
    release: ds_release,
    query_continue_drag: ds_query_continue,
    give_feedback: ds_give_feedback,
};

unsafe extern "system" fn ds_qi(
    this: *mut c_void,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> i32 {
    if ppv.is_null() {
        return E_INVALIDARG;
    }
    if !riid.is_null() && (*riid == IID_IUNKNOWN || *riid == IID_IDROPSOURCE) {
        *ppv = this;
        ds_add_ref(this);
        S_OK
    } else {
        *ppv = std::ptr::null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn ds_add_ref(this: *mut c_void) -> u32 {
    (*(this as *const DropSource))
        .ref_count
        .fetch_add(1, Ordering::Relaxed)
        + 1
}

unsafe extern "system" fn ds_release(this: *mut c_void) -> u32 {
    let prev = (*(this as *const DropSource))
        .ref_count
        .fetch_sub(1, Ordering::AcqRel);
    if prev == 1 {
        drop(Box::from_raw(this as *mut DropSource));
        0
    } else {
        prev - 1
    }
}

unsafe extern "system" fn ds_query_continue(
    _this: *mut c_void,
    f_escape_pressed: i32,
    grf_key_state: u32,
) -> i32 {
    if f_escape_pressed != 0 || (grf_key_state & MK_RBUTTON) != 0 {
        DRAGDROP_S_CANCEL
    } else if (grf_key_state & MK_LBUTTON) == 0 {
        DRAGDROP_S_DROP
    } else {
        S_OK
    }
}

unsafe extern "system" fn ds_give_feedback(_this: *mut c_void, _dw_effect: u32) -> i32 {
    DRAGDROP_S_USEDEFAULTCURSORS
}

// --- COM IEnumFORMATETC ---

#[repr(C)]
struct EnumFormatEtcVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    next: unsafe extern "system" fn(*mut c_void, u32, *mut FormatEtc, *mut u32) -> i32,
    skip: unsafe extern "system" fn(*mut c_void, u32) -> i32,
    reset: unsafe extern "system" fn(*mut c_void) -> i32,
    clone: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct FormatEtcEnum {
    vtbl: &'static EnumFormatEtcVtbl,
    ref_count: AtomicU32,
    index: u32,
}

static ENUM_FORMATETC_VTBL: EnumFormatEtcVtbl = EnumFormatEtcVtbl {
    query_interface: ef_qi,
    add_ref: ef_add_ref,
    release: ef_release,
    next: ef_next,
    skip: ef_skip,
    reset: ef_reset,
    clone: ef_clone,
};

unsafe extern "system" fn ef_qi(
    this: *mut c_void,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> i32 {
    if ppv.is_null() {
        return E_INVALIDARG;
    }
    if !riid.is_null() && (*riid == IID_IUNKNOWN || *riid == IID_IENUMFORMATETC) {
        *ppv = this;
        ef_add_ref(this);
        S_OK
    } else {
        *ppv = std::ptr::null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn ef_add_ref(this: *mut c_void) -> u32 {
    (*(this as *const FormatEtcEnum))
        .ref_count
        .fetch_add(1, Ordering::Relaxed)
        + 1
}

unsafe extern "system" fn ef_release(this: *mut c_void) -> u32 {
    let prev = (*(this as *const FormatEtcEnum))
        .ref_count
        .fetch_sub(1, Ordering::AcqRel);
    if prev == 1 {
        drop(Box::from_raw(this as *mut FormatEtcEnum));
        0
    } else {
        prev - 1
    }
}

unsafe extern "system" fn ef_next(
    this: *mut c_void,
    celt: u32,
    rgelt: *mut FormatEtc,
    pcelt_fetched: *mut u32,
) -> i32 {
    if rgelt.is_null() || (celt > 1 && pcelt_fetched.is_null()) {
        return E_INVALIDARG;
    }
    let obj = &mut *(this as *mut FormatEtcEnum);
    let mut fetched = 0u32;
    while fetched < celt && obj.index < 1 {
        *rgelt.add(fetched as usize) = FormatEtc {
            cf_format: CF_HDROP,
            ptd: std::ptr::null_mut(),
            dw_aspect: DVASPECT_CONTENT,
            lindex: -1,
            tymed: TYMED_HGLOBAL,
        };
        obj.index += 1;
        fetched += 1;
    }
    if !pcelt_fetched.is_null() {
        *pcelt_fetched = fetched;
    }
    if fetched == celt {
        S_OK
    } else {
        S_FALSE
    }
}

unsafe extern "system" fn ef_skip(this: *mut c_void, celt: u32) -> i32 {
    let obj = &mut *(this as *mut FormatEtcEnum);
    let target = obj.index.saturating_add(celt);
    if target <= 1 {
        obj.index = target;
        S_OK
    } else {
        obj.index = 1;
        S_FALSE
    }
}

unsafe extern "system" fn ef_reset(this: *mut c_void) -> i32 {
    (*(this as *mut FormatEtcEnum)).index = 0;
    S_OK
}

unsafe extern "system" fn ef_clone(this: *mut c_void, ppenum: *mut *mut c_void) -> i32 {
    if ppenum.is_null() {
        return E_INVALIDARG;
    }
    let idx = (*(this as *const FormatEtcEnum)).index;
    let copy = Box::new(FormatEtcEnum {
        vtbl: &ENUM_FORMATETC_VTBL,
        ref_count: AtomicU32::new(1),
        index: idx,
    });
    *ppenum = Box::into_raw(copy) as *mut c_void;
    S_OK
}

// --- COM IDataObject (CF_HDROP) ---

#[repr(C)]
struct DataObjectVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_data: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> i32,
    get_data_here: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> i32,
    query_get_data: unsafe extern "system" fn(*mut c_void, *const FormatEtc) -> i32,
    get_canonical_format_etc:
        unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut FormatEtc) -> i32,
    set_data: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *const StgMedium, i32) -> i32,
    enum_format_etc: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
    d_advise: unsafe extern "system" fn(*mut c_void, *const FormatEtc, u32, *mut c_void, *mut u32) -> i32,
    d_unadvise: unsafe extern "system" fn(*mut c_void, u32) -> i32,
    enum_d_advise: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct FileDataObject {
    vtbl: &'static DataObjectVtbl,
    ref_count: AtomicU32,
    wide_paths: Vec<u16>,
}

static DATA_OBJECT_VTBL: DataObjectVtbl = DataObjectVtbl {
    query_interface: do_qi,
    add_ref: do_add_ref,
    release: do_release,
    get_data: do_get_data,
    get_data_here: do_get_data_here,
    query_get_data: do_query_get_data,
    get_canonical_format_etc: do_get_canonical,
    set_data: do_set_data,
    enum_format_etc: do_enum_format_etc,
    d_advise: do_d_advise,
    d_unadvise: do_d_unadvise,
    enum_d_advise: do_enum_d_advise,
};

#[inline]
fn matches_hdrop(fmt: &FormatEtc) -> bool {
    fmt.cf_format == CF_HDROP
        && (fmt.dw_aspect & DVASPECT_CONTENT) != 0
        && (fmt.tymed & TYMED_HGLOBAL) != 0
}

unsafe extern "system" fn do_qi(
    this: *mut c_void,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> i32 {
    if ppv.is_null() {
        return E_INVALIDARG;
    }
    if !riid.is_null() && (*riid == IID_IUNKNOWN || *riid == IID_IDATAOBJECT) {
        *ppv = this;
        do_add_ref(this);
        S_OK
    } else {
        *ppv = std::ptr::null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn do_add_ref(this: *mut c_void) -> u32 {
    (*(this as *const FileDataObject))
        .ref_count
        .fetch_add(1, Ordering::Relaxed)
        + 1
}

unsafe extern "system" fn do_release(this: *mut c_void) -> u32 {
    let prev = (*(this as *const FileDataObject))
        .ref_count
        .fetch_sub(1, Ordering::AcqRel);
    if prev == 1 {
        drop(Box::from_raw(this as *mut FileDataObject));
        0
    } else {
        prev - 1
    }
}

unsafe extern "system" fn do_query_get_data(
    _this: *mut c_void,
    pformatetc: *const FormatEtc,
) -> i32 {
    if pformatetc.is_null() {
        return E_INVALIDARG;
    }
    if matches_hdrop(&*pformatetc) {
        S_OK
    } else {
        DV_E_FORMATETC
    }
}

unsafe extern "system" fn do_get_data(
    this: *mut c_void,
    pformatetc: *const FormatEtc,
    pmedium: *mut StgMedium,
) -> i32 {
    if pformatetc.is_null() || pmedium.is_null() {
        return E_INVALIDARG;
    }
    if !matches_hdrop(&*pformatetc) {
        return DV_E_FORMATETC;
    }

    let obj = &*(this as *const FileDataObject);
    let header_bytes = std::mem::size_of::<DropFiles>();
    let payload_bytes = obj.wide_paths.len() * 2;
    let h_drop = GlobalAlloc(GMEM_MOVEABLE, header_bytes + payload_bytes);
    if h_drop.is_null() {
        return E_OUTOFMEMORY;
    }
    let ptr = GlobalLock(h_drop) as *mut u8;
    if ptr.is_null() {
        GlobalFree(h_drop);
        return E_OUTOFMEMORY;
    }

    *(ptr as *mut DropFiles) = DropFiles {
        p_files: header_bytes as u32,
        pt_x: 0,
        pt_y: 0,
        f_nc: 0,
        f_wide: 1,
    };
    std::ptr::copy_nonoverlapping(
        obj.wide_paths.as_ptr() as *const u8,
        ptr.add(header_bytes),
        payload_bytes,
    );
    GlobalUnlock(h_drop);

    (*pmedium).tymed = TYMED_HGLOBAL;
    (*pmedium).data = h_drop;
    (*pmedium).p_unk_for_release = std::ptr::null_mut();
    S_OK
}

unsafe extern "system" fn do_get_data_here(
    _this: *mut c_void,
    _pformatetc: *const FormatEtc,
    _pmedium: *mut StgMedium,
) -> i32 {
    E_NOTIMPL
}

unsafe extern "system" fn do_get_canonical(
    _this: *mut c_void,
    _pformatetc_in: *const FormatEtc,
    pformatetc_out: *mut FormatEtc,
) -> i32 {
    if !pformatetc_out.is_null() {
        (*pformatetc_out).ptd = std::ptr::null_mut();
    }
    DATA_S_SAMEFORMATETC
}

unsafe extern "system" fn do_set_data(
    _this: *mut c_void,
    _pformatetc: *const FormatEtc,
    _pmedium: *const StgMedium,
    _f_release: i32,
) -> i32 {
    E_NOTIMPL
}

unsafe extern "system" fn do_enum_format_etc(
    _this: *mut c_void,
    dw_direction: u32,
    ppenum: *mut *mut c_void,
) -> i32 {
    if ppenum.is_null() {
        return E_INVALIDARG;
    }
    if dw_direction != DATADIR_GET {
        *ppenum = std::ptr::null_mut();
        return E_NOTIMPL;
    }
    let en = Box::new(FormatEtcEnum {
        vtbl: &ENUM_FORMATETC_VTBL,
        ref_count: AtomicU32::new(1),
        index: 0,
    });
    *ppenum = Box::into_raw(en) as *mut c_void;
    S_OK
}

unsafe extern "system" fn do_d_advise(
    _this: *mut c_void,
    _pformatetc: *const FormatEtc,
    _advf: u32,
    _p_adv_sink: *mut c_void,
    _pdw_connection: *mut u32,
) -> i32 {
    OLE_E_ADVISENOTSUPPORTED
}

unsafe extern "system" fn do_d_unadvise(_this: *mut c_void, _dw_connection: u32) -> i32 {
    OLE_E_ADVISENOTSUPPORTED
}

unsafe extern "system" fn do_enum_d_advise(_this: *mut c_void, ppenum: *mut *mut c_void) -> i32 {
    if !ppenum.is_null() {
        *ppenum = std::ptr::null_mut();
    }
    OLE_E_ADVISENOTSUPPORTED
}

pub fn start_ole_file_drag(wide_paths: Vec<u16>) -> DragOutcome {
    if wide_paths.len() <= 1 {
        return DragOutcome::Cancelled;
    }
    if let Err(hr) = ensure_ole_init() {
        return DragOutcome::Error(hr);
    }

    let data_obj = Box::into_raw(Box::new(FileDataObject {
        vtbl: &DATA_OBJECT_VTBL,
        ref_count: AtomicU32::new(1),
        wide_paths,
    })) as *mut c_void;

    let drop_src = Box::into_raw(Box::new(DropSource {
        vtbl: &DROP_SOURCE_VTBL,
        ref_count: AtomicU32::new(1),
    })) as *mut c_void;

    let mut effect: u32 = DROPEFFECT_NONE;
    let hr = unsafe {
        let res = DoDragDrop(
            data_obj,
            drop_src,
            DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
            &mut effect,
        );
        do_release(data_obj);
        ds_release(drop_src);
        res
    };

    if hr == DRAGDROP_S_DROP {
        DragOutcome::Dropped(effect)
    } else if hr == DRAGDROP_S_CANCEL {
        DragOutcome::Cancelled
    } else {
        DragOutcome::Error(hr)
    }
}

// --- COM IDropTarget (Incoming & Cross-Pane File Drops) ---

const HDROP_FORMAT: FormatEtc = FormatEtc {
    cf_format: CF_HDROP,
    ptd: std::ptr::null_mut(),
    dw_aspect: DVASPECT_CONTENT,
    lindex: -1,
    tymed: TYMED_HGLOBAL,
};

pub type OnDropCallback =
    unsafe fn(*mut c_void, i32, i32, u32, u32, Option<u8>, Vec<PathBuf>) -> u32;

#[derive(Clone, Copy)]
pub struct DropCallbacks {
    pub on_hover: unsafe fn(*mut c_void, i32, i32, u32, u32, Option<u8>) -> u32,
    pub on_leave: unsafe fn(*mut c_void),
    pub on_drop: OnDropCallback,
}

#[repr(C)]
struct DropTargetVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    drag_enter: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, PointL, *mut u32) -> i32,
    drag_over: unsafe extern "system" fn(*mut c_void, u32, PointL, *mut u32) -> i32,
    drag_leave: unsafe extern "system" fn(*mut c_void) -> i32,
    drop: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, PointL, *mut u32) -> i32,
}

#[repr(C)]
struct DropTarget {
    vtbl: &'static DropTargetVtbl,
    ref_count: AtomicU32,
    hwnd: *mut c_void,
    cb: DropCallbacks,
    has_hdrop: bool,
    src_drive: Option<u8>,
}

static DROP_TARGET_VTBL: DropTargetVtbl = DropTargetVtbl {
    query_interface: dt_qi,
    add_ref: dt_add_ref,
    release: dt_release,
    drag_enter: dt_drag_enter,
    drag_over: dt_drag_over,
    drag_leave: dt_drag_leave,
    drop: dt_drop,
};

unsafe fn query_has_hdrop(p_data_obj: *mut c_void) -> bool {
    if p_data_obj.is_null() {
        return false;
    }
    let vtbl = *(p_data_obj as *const *const DataObjectVtbl);
    if vtbl.is_null() {
        return false;
    }
    ((*vtbl).query_get_data)(p_data_obj, &HDROP_FORMAT) == S_OK
}

// O(1) peek at the first path's drive letter (for same-volume Move vs cross-volume Copy)
unsafe fn peek_hdrop_drive(p_data_obj: *mut c_void) -> Option<u8> {
    if p_data_obj.is_null() {
        return None;
    }
    let vtbl = *(p_data_obj as *const *const DataObjectVtbl);
    if vtbl.is_null() {
        return None;
    }
    let mut med = StgMedium {
        tymed: 0,
        data: std::ptr::null_mut(),
        p_unk_for_release: std::ptr::null_mut(),
    };
    if ((*vtbl).get_data)(p_data_obj, &HDROP_FORMAT, &mut med) < 0 {
        return None;
    }
    let mut drive = None;
    if med.tymed == TYMED_HGLOBAL && !med.data.is_null() {
        let total = GlobalSize(med.data);
        let hdr_sz = std::mem::size_of::<DropFiles>();
        if total > hdr_sz {
            let ptr = GlobalLock(med.data) as *const u8;
            if !ptr.is_null() {
                let hdr = std::ptr::read_unaligned(ptr as *const DropFiles);
                let off = hdr.p_files as usize;
                if hdr.f_wide != 0 && off + 4 <= total {
                    let p = ptr.add(off) as *const u16;
                    let c0 = std::ptr::read_unaligned(p);
                    let c1 = std::ptr::read_unaligned(p.add(1));
                    if c0 < 128 && c1 == b':' as u16 {
                        drive = Some((c0 as u8).to_ascii_uppercase());
                    }
                } else if hdr.f_wide == 0 && off + 2 <= total {
                    let c0 = *ptr.add(off);
                    let c1 = *ptr.add(off + 1);
                    if c1 == b':' {
                        drive = Some(c0.to_ascii_uppercase());
                    }
                }
                GlobalUnlock(med.data);
            }
        }
    }
    ReleaseStgMedium(&mut med);
    drive
}

// O(N) direct CF_HDROP extraction (never calls O(N^2) DragQueryFileW)
unsafe fn extract_hdrop_paths(p_data_obj: *mut c_void) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if p_data_obj.is_null() {
        return paths;
    }
    let vtbl = *(p_data_obj as *const *const DataObjectVtbl);
    if vtbl.is_null() {
        return paths;
    }
    let mut med = StgMedium {
        tymed: 0,
        data: std::ptr::null_mut(),
        p_unk_for_release: std::ptr::null_mut(),
    };
    if ((*vtbl).get_data)(p_data_obj, &HDROP_FORMAT, &mut med) < 0 {
        return paths;
    }
    if med.tymed == TYMED_HGLOBAL && !med.data.is_null() {
        let total = GlobalSize(med.data);
        let hdr_sz = std::mem::size_of::<DropFiles>();
        if total > hdr_sz {
            let ptr = GlobalLock(med.data) as *const u8;
            if !ptr.is_null() {
                let hdr = std::ptr::read_unaligned(ptr as *const DropFiles);
                let off = hdr.p_files as usize;
                if off < total {
                    let payload = total - off;
                    if hdr.f_wide != 0 {
                        let u16_len = payload / 2;
                        let mut wide = vec![0u16; u16_len];
                        std::ptr::copy_nonoverlapping(
                            ptr.add(off),
                            wide.as_mut_ptr() as *mut u8,
                            u16_len * 2,
                        );
                        for part in wide.split(|&c| c == 0) {
                            if part.is_empty() {
                                break;
                            }
                            paths.push(PathBuf::from(OsString::from_wide(part)));
                        }
                    } else {
                        let slice = std::slice::from_raw_parts(ptr.add(off), payload);
                        for part in slice.split(|&c| c == 0) {
                            if part.is_empty() {
                                break;
                            }
                            paths.push(PathBuf::from(String::from_utf8_lossy(part).into_owned()));
                        }
                    }
                }
                GlobalUnlock(med.data);
            }
        }
    }
    ReleaseStgMedium(&mut med);
    paths
}

unsafe extern "system" fn dt_qi(
    this: *mut c_void,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> i32 {
    if ppv.is_null() {
        return E_INVALIDARG;
    }
    if !riid.is_null() && (*riid == IID_IUNKNOWN || *riid == IID_IDROPTARGET) {
        *ppv = this;
        dt_add_ref(this);
        S_OK
    } else {
        *ppv = std::ptr::null_mut();
        E_NOINTERFACE
    }
}

unsafe extern "system" fn dt_add_ref(this: *mut c_void) -> u32 {
    (*(this as *const DropTarget))
        .ref_count
        .fetch_add(1, Ordering::Relaxed)
        + 1
}

unsafe extern "system" fn dt_release(this: *mut c_void) -> u32 {
    let prev = (*(this as *const DropTarget))
        .ref_count
        .fetch_sub(1, Ordering::AcqRel);
    if prev == 1 {
        drop(Box::from_raw(this as *mut DropTarget));
        0
    } else {
        prev - 1
    }
}

unsafe extern "system" fn dt_drag_enter(
    this: *mut c_void,
    p_data_obj: *mut c_void,
    grf_key_state: u32,
    pt: PointL,
    pdw_effect: *mut u32,
) -> i32 {
    let dt = &mut *(this as *mut DropTarget);
    dt.has_hdrop = query_has_hdrop(p_data_obj);
    dt.src_drive = if dt.has_hdrop {
        peek_hdrop_drive(p_data_obj)
    } else {
        None
    };
    if !pdw_effect.is_null() {
        let allowed = *pdw_effect;
        *pdw_effect = if dt.has_hdrop {
            (dt.cb.on_hover)(dt.hwnd, pt.x, pt.y, grf_key_state, allowed, dt.src_drive)
        } else {
            DROPEFFECT_NONE
        };
    }
    S_OK
}

unsafe extern "system" fn dt_drag_over(
    this: *mut c_void,
    grf_key_state: u32,
    pt: PointL,
    pdw_effect: *mut u32,
) -> i32 {
    let dt = &*(this as *const DropTarget);
    if !pdw_effect.is_null() {
        let allowed = *pdw_effect;
        *pdw_effect = if dt.has_hdrop {
            (dt.cb.on_hover)(dt.hwnd, pt.x, pt.y, grf_key_state, allowed, dt.src_drive)
        } else {
            DROPEFFECT_NONE
        };
    }
    S_OK
}

unsafe extern "system" fn dt_drag_leave(this: *mut c_void) -> i32 {
    let dt = &mut *(this as *mut DropTarget);
    dt.has_hdrop = false;
    dt.src_drive = None;
    (dt.cb.on_leave)(dt.hwnd);
    S_OK
}

unsafe extern "system" fn dt_drop(
    this: *mut c_void,
    p_data_obj: *mut c_void,
    grf_key_state: u32,
    pt: PointL,
    pdw_effect: *mut u32,
) -> i32 {
    let dt = &mut *(this as *mut DropTarget);
    let src_drive = dt.src_drive.take();
    let has = dt.has_hdrop;
    dt.has_hdrop = false;

    let allowed = if pdw_effect.is_null() {
        DROPEFFECT_COPY | DROPEFFECT_MOVE
    } else {
        *pdw_effect
    };

    let result_eff = if has {
        let paths = extract_hdrop_paths(p_data_obj);
        if paths.is_empty() {
            (dt.cb.on_leave)(dt.hwnd);
            DROPEFFECT_NONE
        } else {
            (dt.cb.on_drop)(
                dt.hwnd,
                pt.x,
                pt.y,
                grf_key_state,
                allowed,
                src_drive,
                paths,
            )
        }
    } else {
        (dt.cb.on_leave)(dt.hwnd);
        DROPEFFECT_NONE
    };

    if !pdw_effect.is_null() {
        *pdw_effect = result_eff;
    }
    S_OK
}

pub fn register_drop_target(hwnd: *mut c_void, cb: DropCallbacks) -> Result<(), i32> {
    ensure_ole_init()?;
    let target = Box::into_raw(Box::new(DropTarget {
        vtbl: &DROP_TARGET_VTBL,
        ref_count: AtomicU32::new(1),
        hwnd,
        cb,
        has_hdrop: false,
        src_drive: None,
    })) as *mut c_void;

    unsafe {
        let hr = RegisterDragDrop(hwnd, target);
        dt_release(target);
        if hr >= 0 {
            Ok(())
        } else {
            Err(hr)
        }
    }
}

pub fn revoke_drop_target(hwnd: *mut c_void) {
    unsafe {
        let _ = RevokeDragDrop(hwnd);
    }
}
