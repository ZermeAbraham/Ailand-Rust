//! Native OLE Drag & Drop (`IDropTarget` for drop-in + `IDataObject`/`IDropSource` for drag-out).

mod drag_out;
mod drop_target;

use std::path::PathBuf;

use windows::core::Result;
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

pub use drag_out::{start_shelf_drag_out, start_shelf_drag_out_all};
pub use drop_target::{register_drop_target, revoke_drop_target, DropTargetHandle};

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
