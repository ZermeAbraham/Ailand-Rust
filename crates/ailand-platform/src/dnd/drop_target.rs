//! Native OLE `IDropTarget` with atomic live DPI scaling (`DropTargetHandle::set_dpi`).

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use windows::core::{implement, Ref, Result};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, POINTL, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop, DROPEFFECT,
    DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::DropEvent;

pub(super) const CF_DIB: u16 = 8;
pub(super) const CF_UNICODETEXT: u16 = 13;
pub(super) const CF_HDROP: u16 = 15;
pub(super) const CF_DIBV5: u16 = 17;

pub(super) fn fmt_hglobal(cf: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: cf,
        ptd: ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

/// Handle returned by `register_drop_target` so `WM_DPICHANGED` updates coordinates live.
#[derive(Clone)]
pub struct DropTargetHandle {
    dpi_bits: Arc<AtomicU32>,
}

impl DropTargetHandle {
    pub fn set_dpi(&self, scale: f32) {
        self.dpi_bits.store(scale.max(0.5).to_bits(), Ordering::Relaxed);
    }
}

fn pointl_to_dip(hwnd: HWND, pt: &POINTL, dpi_bits: &AtomicU32) -> (f32, f32) {
    let mut p = POINT { x: pt.x, y: pt.y };
    unsafe {
        let _ = ScreenToClient(hwnd, &mut p);
    }
    let s = f32::from_bits(dpi_bits.load(Ordering::Relaxed)).max(0.5);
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
    dpi_bits: Arc<AtomicU32>,
    tx: Sender<DropEvent>,
    outgoing_drag: Arc<AtomicBool>,
    accepted: AtomicBool,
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
                    let (x, y) = pointl_to_dip(hwnd, pt, &self.dpi_bits);
                    post_event(hwnd, self.notify_msg, &self.tx, DropEvent::Enter(x, y));
                }
            }
        }
        self.accepted.store(effect != DROPEFFECT_NONE, Ordering::Relaxed);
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
        let effect = if self.outgoing_drag.load(Ordering::Relaxed)
            || !self.accepted.load(Ordering::Relaxed)
        {
            DROPEFFECT_NONE
        } else {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            let (x, y) = pointl_to_dip(hwnd, pt, &self.dpi_bits);
            post_event(hwnd, self.notify_msg, &self.tx, DropEvent::Over(x, y));
            DROPEFFECT_COPY
        };
        if !pdweffect.is_null() {
            unsafe { *pdweffect = effect };
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if self.accepted.swap(false, Ordering::Relaxed) {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            post_event(hwnd, self.notify_msg, &self.tx, DropEvent::Leave);
        }
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Ref<'_, IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.accepted.store(false, Ordering::Relaxed);
        let mut effect = DROPEFFECT_NONE;
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        let (x, y) = pointl_to_dip(hwnd, pt, &self.dpi_bits);

        if !self.outgoing_drag.load(Ordering::Relaxed) {
            if let Some(obj) = pdataobj.as_ref() {
                if let Some(files) = extract_hdrop(obj) {
                    effect = DROPEFFECT_COPY;
                    post_event(hwnd, self.notify_msg, &self.tx, DropEvent::DropFiles(files, x, y));
                } else if let Some(dib) =
                    extract_bytes_fmt(obj, CF_DIBV5).or_else(|| extract_bytes_fmt(obj, CF_DIB))
                {
                    effect = DROPEFFECT_COPY;
                    post_event(hwnd, self.notify_msg, &self.tx, DropEvent::DropDib(dib, x, y));
                } else if let Some(text) = extract_unicode_text(obj) {
                    effect = DROPEFFECT_COPY;
                    post_event(hwnd, self.notify_msg, &self.tx, DropEvent::DropText(text, x, y));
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
) -> Result<DropTargetHandle> {
    let dpi_bits = Arc::new(AtomicU32::new(dpi_scale.max(0.5).to_bits()));
    let target: IDropTarget = IslandDropTarget {
        hwnd_raw: hwnd.0 as isize,
        notify_msg,
        dpi_bits: Arc::clone(&dpi_bits),
        tx,
        outgoing_drag,
        accepted: AtomicBool::new(false),
    }
    .into();
    unsafe { RegisterDragDrop(hwnd, &target)? };
    Ok(DropTargetHandle { dpi_bits })
}

pub fn revoke_drop_target(hwnd: HWND) {
    unsafe {
        let _ = RevokeDragDrop(hwnd);
    }
}
