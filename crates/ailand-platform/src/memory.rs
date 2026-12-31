//! Idle heap optimization and working-set compaction helpers for `Ailand-Rust` (MIT).
//!
//! Reference technique inspired by `Joansitoh/lumbak` (`crates/platform/src/memory.rs`, MIT):
//! enables `HeapOptimizeResources`, compacts process heaps via `HeapCompact`, and optionally
//! trims cold pages via `K32EmptyWorkingSet` ONLY when strictly idle or after closing lazy windows.

use std::mem::size_of;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Memory::{
    GetProcessHeap, GetProcessHeaps, HeapCompact, HeapOptimizeResources, HeapSetInformation,
    HEAP_FLAGS,
};
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::SystemServices::{
    HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, HEAP_OPTIMIZE_RESOURCES_INFORMATION,
};
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};

/// Enables `HeapOptimizeResources` on all process heaps and calls `HeapCompact` on each.
pub fn compact_heaps() {
    unsafe {
        let info = HEAP_OPTIMIZE_RESOURCES_INFORMATION {
            Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION,
            Flags: 0,
        };
        let _ = HeapSetInformation(
            None,
            HeapOptimizeResources,
            Some((&info as *const HEAP_OPTIMIZE_RESOURCES_INFORMATION).cast()),
            size_of::<HEAP_OPTIMIZE_RESOURCES_INFORMATION>(),
        );

        let mut heaps = [HANDLE::default(); 64];
        let count = GetProcessHeaps(&mut heaps) as usize;
        if count == 0 {
            if let Ok(h) = GetProcessHeap() {
                if !h.is_invalid() {
                    let _ = HeapCompact(h, HEAP_FLAGS(0));
                }
            }
            return;
        }
        let n = count.min(heaps.len());
        for &h in &heaps[..n] {
            if !h.is_invalid() {
                let _ = HeapCompact(h, HEAP_FLAGS(0));
            }
        }
    }
}

/// Trims cold pages from the current process working set (`K32EmptyWorkingSet` with
/// `SetProcessWorkingSetSize` fallback). Never invoke during active animations or playback.
pub fn empty_working_set() {
    unsafe {
        let proc_h = GetCurrentProcess();
        let ok = K32EmptyWorkingSet(proc_h);
        if !ok.as_bool() {
            let _ = SetProcessWorkingSetSize(proc_h, usize::MAX, usize::MAX);
        }
    }
}

/// Compacts process heaps and optionally empties the process working set.
pub fn compact_idle_memory(empty_ws: bool) {
    compact_heaps();
    if empty_ws {
        empty_working_set();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_heaps_and_idle_memory_no_ws_are_safe() {
        compact_heaps();
        compact_idle_memory(false);
    }
}
