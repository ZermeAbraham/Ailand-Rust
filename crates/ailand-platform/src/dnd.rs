//! Native OLE Drag & Drop (`IDropTarget` for drop-in + `IDataObject`/`IDropSource` for drag-out).

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use windows::core::{implement, Error, Ref, Result, BOOL};
use windows::Win32::Foundation::{
    GlobalFree, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC,
    E_NOTIMPL, HGLOBAL, HWND, LPARAM, POINT, POINTL, S_OK, WPARAM,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, DVASPECT_CONTENT,
    FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, IDropTarget, IDropTarget_Impl, OleInitialize,
    OleUninitialize, ReleaseStgMedium, RegisterDragDrop, RevokeDragDrop, DROPEFFECT,
    DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::{DragQueryFileW, SHCreateStdEnumFmtEtc, DROPFILES, HDROP};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const CF_DIB: u16 = 8;
const CF_UNICODETEXT: u16 = 13;
const CF_HDROP: u16 = 15;
const CF_DIBV5: u16 = 17;

/// RAII guard for STA OLE initialization (replaces plain `CoInitializeEx`).
pub struct OleGuard;

impl OleGuard {
    pub fn init() -> Result<Self> {
        unsafe { OleInitialize(None)? };
        Ok(Self)
    }
}

impl Drop for OleGuard {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

/// High-level drag & drop events forwarded to the island window message loop.
pub enum DropEvent {
    Enter(f32, f32),
    Over(f32, f32),
    Leave,
    DropFiles(Vec<PathBuf>, f32, f32),
    DropText(String, f32, f32),
    DropDib(Vec<u8>, f32, f32),
}

fn fmt_hglobal(cf: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: cf,
        ptd: ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn pointl_to_dip(hwnd: HWND, pt: &POINTL, dpi_scale: f32) -> (f32, f32) {
    let mut p = POINT { x: pt.x, y: pt.y };
    unsafe {
        let _ = ScreenToClient(hwnd, &mut p);
    }
    let s = dpi_scale.max(0.5);
    (p.x as f32 / s, p.y as f32 / s)
}

fn post_event(hwnd: HWND, msg: u32, tx: &Sender<DropEvent>, ev: DropEvent) {
    let _ = tx.send(ev);
    unsafe {
        let _ = PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0));
    }
}

fn can_accept_data(obj: &IDataObject) -> bool {
    unsafe {
        obj.QueryGetData(&fmt_hglobal(CF_HDROP)).is_ok()
            || obj.QueryGetData(&fmt_hglobal(CF_DIBV5)).is_ok()
            || obj.QueryGetData(&fmt_hglobal(CF_DIB)).is_ok()
            || obj.QueryGetData(&fmt_hglobal(CF_UNICODETEXT)).is_ok()
    }
}

fn extract_hdrop(obj: &IDataObject) -> Option<Vec<PathBuf>> {
    unsafe {
        let mut stg = obj.GetData(&fmt_hglobal(CF_HDROP)).ok()?;
        let hdrop = HDROP(stg.u.hGlobal.0);
        let count = DragQueryFileW(hdrop, u32::MAX, None);
        let mut out = Vec::new();
        for i in 0..count {
            let len = DragQueryFileW(hdrop, i, None);
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let got = DragQueryFileW(hdrop, i, Some(&mut buf));
            if got > 0 {
                out.push(PathBuf::from(String::from_utf16_lossy(&buf[..got as usize])));
            }
        }
        ReleaseStgMedium(&mut stg);
        (!out.is_empty()).then_some(out)
    }
}

fn extract_bytes_fmt(obj: &IDataObject, cf: u16) -> Option<Vec<u8>> {
    unsafe {
        let mut stg = obj.GetData(&fmt_hglobal(cf)).ok()?;
        let hmem = stg.u.hGlobal;
        let size = GlobalSize(hmem);
        let out = if size > 0 && size <= 64 * 1024 * 1024 {
            let ptr = GlobalLock(hmem);
            if !ptr.is_null() {
                let data = std::slice::from_raw_parts(ptr.cast::<u8>(), size).to_vec();
                let _ = GlobalUnlock(hmem);
                Some(data)
            } else {
                None
            }
        } else {
            None
        };
        ReleaseStgMedium(&mut stg);
        out
    }
}

fn extract_unicode_text(obj: &IDataObject) -> Option<String> {
    let bytes = extract_bytes_fmt(obj, CF_UNICODETEXT)?;
    let mut wide = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let code = u16::from_le_bytes([pair[0], pair[1]]);
        if code == 0 {
            break;
        }
        wide.push(code);
    }
    let s = String::from_utf16_lossy(&wide);
    (!s.trim().is_empty()).then_some(s)
}

#[implement(IDropTarget)]
struct IslandDropTarget {
    hwnd_raw: isize,
    notify_msg: u32,
    dpi_scale: f32,
    tx: Sender<DropEvent>,
    outgoing_drag: Arc<AtomicBool>,
}

impl IDropTarget_Impl for IslandDropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: Ref<'_, IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let mut effect = DROPEFFECT_NONE;
        if !self.outgoing_drag.load(Ordering::Relaxed) {
            if let Some(obj) = pdataobj.as_ref() {
                if can_accept_data(obj) {
                    effect = DROPEFFECT_COPY;
                    let hwnd = HWND(self.hwnd_raw as *mut c_void);
                    let (x, y) = pointl_to_dip(hwnd, pt, self.dpi_scale);
                    post_event(hwnd, self.notify_msg, &self.tx, DropEvent::Enter(x, y));
                }
            }
        }
        if !pdweffect.is_null() {
            unsafe { *pdweffect = effect };
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let effect = if self.outgoing_drag.load(Ordering::Relaxed) {
            DROPEFFECT_NONE
        } else {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            let (x, y) = pointl_to_dip(hwnd, pt, self.dpi_scale);
            post_event(hwnd, self.notify_msg, &self.tx, DropEvent::Over(x, y));
            DROPEFFECT_COPY
        };
        if !pdweffect.is_null() {
            unsafe { *pdweffect = effect };
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        post_event(hwnd, self.notify_msg, &self.tx, DropEvent::Leave);
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Ref<'_, IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let mut effect = DROPEFFECT_NONE;
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        let (x, y) = pointl_to_dip(hwnd, pt, self.dpi_scale);

        if !self.outgoing_drag.load(Ordering::Relaxed) {
            if let Some(obj) = pdataobj.as_ref() {
                if let Some(files) = extract_hdrop(obj) {
                    effect = DROPEFFECT_COPY;
                    post_event(
                        hwnd,
                        self.notify_msg,
                        &self.tx,
                        DropEvent::DropFiles(files, x, y),
                    );
                } else if let Some(dib) =
                    extract_bytes_fmt(obj, CF_DIBV5).or_else(|| extract_bytes_fmt(obj, CF_DIB))
                {
                    effect = DROPEFFECT_COPY;
                    post_event(
                        hwnd,
                        self.notify_msg,
                        &self.tx,
                        DropEvent::DropDib(dib, x, y),
                    );
                } else if let Some(text) = extract_unicode_text(obj) {
                    effect = DROPEFFECT_COPY;
                    post_event(
                        hwnd,
                        self.notify_msg,
                        &self.tx,
                        DropEvent::DropText(text, x, y),
                    );
                } else {
                    post_event(hwnd, self.notify_msg, &self.tx, DropEvent::Leave);
                }
            }
        }
        if !pdweffect.is_null() {
            unsafe { *pdweffect = effect };
        }
        Ok(())
    }
}

pub fn register_drop_target(
    hwnd: HWND,
    notify_msg: u32,
    dpi_scale: f32,
    tx: Sender<DropEvent>,
    outgoing_drag: Arc<AtomicBool>,
) -> Result<()> {
    let target: IDropTarget = IslandDropTarget {
        hwnd_raw: hwnd.0 as isize,
        notify_msg,
        dpi_scale,
        tx,
        outgoing_drag,
    }
    .into();
    unsafe { RegisterDragDrop(hwnd, &target) }
}

pub fn revoke_drop_target(hwnd: HWND) {
    unsafe {
        let _ = RevokeDragDrop(hwnd);
    }
}

// ── Drag-Out (Shelf -> Explorer / Apps) ─────────────────────────────────────

fn alloc_hglobal(bytes: &[u8]) -> Result<HGLOBAL> {
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len())?;
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return Err(Error::from(DV_E_FORMATETC));
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(hmem);
        Ok(hmem)
    }
}

fn build_hdrop_bytes_multi(paths: &[PathBuf]) -> Vec<u8> {
    let header_sz = std::mem::size_of::<DROPFILES>();
    let mut wide: Vec<u16> = Vec::new();
    for p in paths {
        wide.extend(p.to_string_lossy().encode_utf16());
        wide.push(0);
    }
    wide.push(0); // double-NUL terminator

    let mut buf = vec![0u8; header_sz + wide.len() * 2];
    let df = DROPFILES {
        pFiles: header_sz as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    unsafe {
        ptr::copy_nonoverlapping(
            (&df as *const DROPFILES).cast::<u8>(),
            buf.as_mut_ptr(),
            header_sz,
        );
    }
    let str_bytes: Vec<u8> = wide.iter().flat_map(|c| c.to_le_bytes()).collect();
    buf[header_sz..].copy_from_slice(&str_bytes);
    buf
}

#[implement(IDropSource)]
struct ShelfDropSource;

impl IDropSource_Impl for ShelfDropSource_Impl {
    fn QueryContinueDrag(
        &self,
        fescapepressed: BOOL,
        grfkeystate: MODIFIERKEYS_FLAGS,
    ) -> windows::core::HRESULT {
        if fescapepressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> windows::core::HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

#[implement(IDataObject)]
struct ShelfDataObject {
    hdrop_bytes: Vec<u8>,
    text_bytes: Option<Vec<u8>>,
}

impl IDataObject_Impl for ShelfDataObject_Impl {
    fn GetData(&self, pformatetcin: *const FORMATETC) -> Result<STGMEDIUM> {
        if pformatetcin.is_null() {
            return Err(Error::from(DV_E_FORMATETC));
        }
        let fmt = unsafe { &*pformatetcin };
        if (fmt.tymed & TYMED_HGLOBAL.0 as u32) == 0 {
            return Err(Error::from(DV_E_FORMATETC));
        }
        let bytes = if fmt.cfFormat == CF_HDROP {
            self.hdrop_bytes.as_slice()
        } else if fmt.cfFormat == CF_UNICODETEXT {
            self.text_bytes
                .as_deref()
                .ok_or_else(|| Error::from(DV_E_FORMATETC))?
        } else {
            return Err(Error::from(DV_E_FORMATETC));
        };
        let hmem = alloc_hglobal(bytes)?;
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: hmem },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        })
    }

    fn GetDataHere(&self, _pformatetc: *const FORMATETC, _pmedium: *mut STGMEDIUM) -> Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> windows::core::HRESULT {
        if pformatetc.is_null() {
            return DV_E_FORMATETC;
        }
        let fmt = unsafe { &*pformatetc };
        if (fmt.tymed & TYMED_HGLOBAL.0 as u32) == 0 {
            return DV_E_FORMATETC;
        }
        if fmt.cfFormat == CF_HDROP
            || (fmt.cfFormat == CF_UNICODETEXT && self.text_bytes.is_some())
        {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetCanonicalFormatEtc(
        &self,
        _pformatectin: *const FORMATETC,
        pformatetcout: *mut FORMATETC,
    ) -> windows::core::HRESULT {
        if !pformatetcout.is_null() {
            unsafe { (*pformatetcout).ptd = ptr::null_mut() };
        }
        windows::Win32::Foundation::DATA_S_SAMEFORMATETC
    }

    fn SetData(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *const STGMEDIUM,
        _frelease: BOOL,
    ) -> Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> Result<IEnumFORMATETC> {
        if dwdirection != 1 {
            return Err(Error::from(E_NOTIMPL));
        }
        let mut fmts = vec![fmt_hglobal(CF_HDROP)];
        if self.text_bytes.is_some() {
            fmts.push(fmt_hglobal(CF_UNICODETEXT));
        }
        unsafe { SHCreateStdEnumFmtEtc(&fmts) }
    }

    fn DAdvise(
        &self,
        _pformatetc: *const FORMATETC,
        _advf: u32,
        _padvsink: Ref<'_, IAdviseSink>,
    ) -> Result<u32> {
        Err(Error::from(E_NOTIMPL))
    }

    fn DUnadvise(&self, _dwconnection: u32) -> Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(Error::from(E_NOTIMPL))
    }
}

/// Starts a synchronous OLE drag-out operation for a Shelf file or text note.
pub fn start_shelf_drag_out(path: &Path, text_snippet: Option<&str>) -> bool {
    if !path.exists() {
        return false;
    }
    let hdrop_bytes = build_hdrop_bytes_multi(&[path.to_path_buf()]);
    let text_bytes = text_snippet.map(|s| {
        let mut w: Vec<u16> = s.encode_utf16().collect();
        w.push(0);
        w.iter().flat_map(|c| c.to_le_bytes()).collect()
    });
    let data_obj: IDataObject = ShelfDataObject {
        hdrop_bytes,
        text_bytes,
    }
    .into();
    let drop_src: IDropSource = ShelfDropSource.into();
    let mut out_effect = DROPEFFECT_NONE;
    unsafe {
        let _ = DoDragDrop(
            &data_obj,
            &drop_src,
            DROPEFFECT_COPY | DROPEFFECT_LINK,
            &mut out_effect,
        );
    }
    out_effect != DROPEFFECT_NONE
}

/// Starts a synchronous OLE drag-out operation packaging ALL existing Shelf items together.
pub fn start_shelf_drag_out_all(paths: &[PathBuf]) -> bool {
    let valid: Vec<PathBuf> = paths.iter().filter(|p| p.exists()).cloned().collect();
    if valid.is_empty() {
        return false;
    }
    let hdrop_bytes = build_hdrop_bytes_multi(&valid);
    let data_obj: IDataObject = ShelfDataObject {
        hdrop_bytes,
        text_bytes: None,
    }
    .into();
    let drop_src: IDropSource = ShelfDropSource.into();
    let mut out_effect = DROPEFFECT_NONE;
    unsafe {
        let _ = DoDragDrop(
            &data_obj,
            &drop_src,
            DROPEFFECT_COPY | DROPEFFECT_LINK,
            &mut out_effect,
        );
    }
    out_effect != DROPEFFECT_NONE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdrop_multi_encodes_all_paths_with_double_nul() {
        let bytes = build_hdrop_bytes_multi(&[
            PathBuf::from(r"C:\a.txt"),
            PathBuf::from(r"C:\b.txt"),
        ]);
        let hdr = std::mem::size_of::<DROPFILES>();
        let units: Vec<u16> = bytes[hdr..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert!(units.ends_with(&[0, 0]));
        let text = String::from_utf16_lossy(&units);
        assert!(text.contains(r"C:\a.txt"));
        assert!(text.contains(r"C:\b.txt"));
    }
}
