//! Shelf drag-out intent resolution and deferred OLE drag-out executed AFTER dropping `&mut AppState`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use ailand_core::ExpandedAction;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

use crate::dnd::{start_shelf_drag_out, start_shelf_drag_out_all};

const MK_CONTROL_FLAG: usize = 0x0008;
const VK_CONTROL_CODE: i32 = 0x11;
const VK_LCONTROL_CODE: i32 = 0xA2;
const VK_RCONTROL_CODE: i32 = 0xA3;

/// Checks Ctrl state from both the mouse message `wParam` flags and live async key state.
pub(super) fn is_ctrl_down(wparam_flags: usize) -> bool {
    if (wparam_flags & MK_CONTROL_FLAG) != 0 {
        return true;
    }
    unsafe {
        (GetAsyncKeyState(VK_CONTROL_CODE) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_LCONTROL_CODE) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_RCONTROL_CODE) as u16 & 0x8000) != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShelfDragCandidate {
    None,
    Single(usize),
    All,
}

/// Resolves whether a `WM_LBUTTONDOWN` inside the Shelf tab arms a single-item or all-items drag.
pub(super) fn resolve_shelf_mouse_down(
    hit: Option<ExpandedAction>,
    in_grid: bool,
    ctrl_down: bool,
    item_count: usize,
    scroll: usize,
) -> ShelfDragCandidate {
    if item_count == 0 {
        return ShelfDragCandidate::None;
    }
    if matches!(hit, Some(ExpandedAction::ShelfRemove(_))) {
        return ShelfDragCandidate::None;
    }
    if matches!(hit, Some(ExpandedAction::ShelfDragAll)) {
        return ShelfDragCandidate::All;
    }
    if ctrl_down
        && (matches!(
            hit,
            Some(ExpandedAction::ShelfTile(_) | ExpandedAction::ShelfExtractZip(_))
        ) || in_grid)
    {
        return ShelfDragCandidate::All;
    }
    if let Some(ExpandedAction::ShelfTile(vis_idx)) = hit {
        let abs_idx = scroll.saturating_add(vis_idx);
        if abs_idx < item_count {
            return ShelfDragCandidate::Single(abs_idx);
        }
    }
    ShelfDragCandidate::None
}

pub(super) enum PendingDrag {
    Single {
        path: PathBuf,
        snippet: Option<String>,
        is_text: bool,
        flag: Arc<AtomicBool>,
    },
    All {
        paths: Vec<PathBuf>,
        flag: Arc<AtomicBool>,
    },
}

impl PendingDrag {
    pub(super) fn run(self) {
        match self {
            PendingDrag::Single { path, snippet, is_text, flag } => {
                flag.store(true, Ordering::Relaxed);
                let _ = start_shelf_drag_out(Path::new(&path), snippet.as_deref(), is_text);
                flag.store(false, Ordering::Relaxed);
            }
            PendingDrag::All { paths, flag } => {
                flag.store(true, Ordering::Relaxed);
                let _ = start_shelf_drag_out_all(&paths);
                flag.store(false, Ordering::Relaxed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_ctrl_drag_all_and_single_item_drag() {
        assert_eq!(
            resolve_shelf_mouse_down(Some(ExpandedAction::ShelfTile(1)), true, true, 3, 0),
            ShelfDragCandidate::All
        );
        assert_eq!(
            resolve_shelf_mouse_down(None, true, true, 3, 0),
            ShelfDragCandidate::All
        );
        assert_eq!(
            resolve_shelf_mouse_down(Some(ExpandedAction::ShelfExtractZip(0)), true, true, 3, 0),
            ShelfDragCandidate::All
        );
        assert_eq!(
            resolve_shelf_mouse_down(Some(ExpandedAction::ShelfDragAll), false, false, 3, 0),
            ShelfDragCandidate::All
        );
        assert_eq!(
            resolve_shelf_mouse_down(Some(ExpandedAction::ShelfRemove(0)), true, true, 3, 0),
            ShelfDragCandidate::None
        );
        assert_eq!(
            resolve_shelf_mouse_down(Some(ExpandedAction::ShelfTile(1)), true, false, 3, 1),
            ShelfDragCandidate::Single(2)
        );
        assert_eq!(
            resolve_shelf_mouse_down(Some(ExpandedAction::ShelfTile(0)), true, true, 0, 0),
            ShelfDragCandidate::None
        );
    }
}
