//! OLE Drag-Out (`IDataObject` + `IDropSource`) for Shelf items and full-text notes (<= 64 KB).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::ptr;

use windows::core::{implement, Error, Ref, Result, BOOL};
use windows::Win32::Foundation::{
    GlobalFree, DATA_S_SAMEFORMATETC, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP,
    DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, E_NOTIMPL, HGLOBAL, POINT, S_OK,
};
use windows::Win32::System::Com::{
    IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, FORMATETC,
    STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
    DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::{SHCreateStdEnumFmtEtc, DROPFILES};

use super::drop_target::{fmt_hglobal, CF_HDROP, CF_UNICODETEXT};

const MAX_DRAG_TEXT_BYTES: u64 = 64 * 1024;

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

fn normalize_hdrop_path(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('/', "\\");
    if let Some(stripped) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{stripped}")
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        raw
    }
}

fn build_hdrop_bytes_multi(paths: &[PathBuf]) -> Vec<u8> {
    let header_sz = std::mem::size_of::<DROPFILES>();
    let mut wide: Vec<u16> = Vec::new();
    for p in paths {
        wide.extend(normalize_hdrop_path(p).encode_utf16());
        wide.push(0);
    }
    wide.push(0);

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

fn read_text_file_bounded(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_DRAG_TEXT_BYTES).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    (!text.is_empty()).then_some(text)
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
            self.text_bytes.as_deref().ok_or_else(|| Error::from(DV_E_FORMATETC))?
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
        if fmt.cfFormat == CF_HDROP || (fmt.cfFormat == CF_UNICODETEXT && self.text_bytes.is_some()) {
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
        DATA_S_SAMEFORMATETC
    }

    fn SetData(&self, _p: *const FORMATETC, _m: *const STGMEDIUM, _f: BOOL) -> Result<()> {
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

    fn DAdvise(&self, _p: *const FORMATETC, _a: u32, _s: Ref<'_, IAdviseSink>) -> Result<u32> {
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
/// When `include_full_text` is true, reads up to 64 KB from `path` (falling back to `text_snippet`).
pub fn start_shelf_drag_out(path: &Path, text_snippet: Option<&str>, include_full_text: bool) -> bool {
    if !path.exists() {
        return false;
    }
    let hdrop_bytes = build_hdrop_bytes_multi(&[path.to_path_buf()]);
    let full_text = if include_full_text {
        read_text_file_bounded(path)
    } else {
        None
    };
    let effective_text = full_text.as_deref().or(text_snippet);
    let text_bytes = effective_text.map(|s| {
        let mut w: Vec<u16> = s.encode_utf16().collect();
        w.push(0);
        w.iter().flat_map(|c| c.to_le_bytes()).collect()
    });
    let data_obj: IDataObject = ShelfDataObject { hdrop_bytes, text_bytes }.into();
    let drop_src: IDropSource = ShelfDropSource.into();
    let mut out_effect = DROPEFFECT_NONE;
    unsafe {
        let _ = DoDragDrop(&data_obj, &drop_src, DROPEFFECT_COPY | DROPEFFECT_LINK, &mut out_effect);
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
    let data_obj: IDataObject = ShelfDataObject { hdrop_bytes, text_bytes: None }.into();
    let drop_src: IDropSource = ShelfDropSource.into();
    let mut out_effect = DROPEFFECT_NONE;
    unsafe {
        let _ = DoDragDrop(&data_obj, &drop_src, DROPEFFECT_COPY | DROPEFFECT_LINK, &mut out_effect);
    }
    out_effect != DROPEFFECT_NONE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdrop_multi_encodes_all_paths_with_double_nul() {
        let bytes = build_hdrop_bytes_multi(&[
            PathBuf::from(r"\\?\C:\a.txt"),
            PathBuf::from(r"C:/sub/b.txt"),
            PathBuf::from(r"D:\c.png"),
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
        assert!(!text.contains(r"\\?\"));
        assert!(text.contains(r"C:\sub\b.txt"));
        assert!(text.contains(r"D:\c.png"));

        // Verify real Win32 IDataObject::GetData(CF_HDROP) + DragQueryFileW round-trip
        let data_obj: IDataObject = ShelfDataObject { hdrop_bytes: bytes, text_bytes: None }.into();
        let mut stg = unsafe { data_obj.GetData(&fmt_hglobal(CF_HDROP)).expect("GetData CF_HDROP") };
        unsafe {
            let hdrop = windows::Win32::UI::Shell::HDROP(stg.u.hGlobal.0);
            let count = windows::Win32::UI::Shell::DragQueryFileW(hdrop, u32::MAX, None);
            assert_eq!(count, 3);
            let mut extracted = Vec::new();
            for i in 0..count {
                let len = windows::Win32::UI::Shell::DragQueryFileW(hdrop, i, None);
                let mut buf = vec![0u16; (len + 1) as usize];
                let got = windows::Win32::UI::Shell::DragQueryFileW(hdrop, i, Some(&mut buf));
                extracted.push(String::from_utf16_lossy(&buf[..got as usize]));
            }
            windows::Win32::System::Ole::ReleaseStgMedium(&mut stg);
            assert_eq!(extracted, vec![r"C:\a.txt", r"C:\sub\b.txt", r"D:\c.png"]);
        }
    }
}
