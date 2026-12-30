//! Lightweight Win32 self-telemetry and minute-aligned local clock helper.

use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};

/// Hints the OS to trim cold pages out of the working set when the island settles to idle.
pub fn trim_process_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MemorySnapshot {
    pub private_mb: f32,
    pub working_set_mb: f32,
}

pub fn sample_memory() -> MemorySnapshot {
    let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            pmc.cb,
        )
    };
    if ok.as_bool() {
        MemorySnapshot {
            private_mb: pmc.PrivateUsage as f32 / (1024.0 * 1024.0),
            working_set_mb: pmc.WorkingSetSize as f32 / (1024.0 * 1024.0),
        }
    } else {
        MemorySnapshot::default()
    }
}

/// Returns `("HH:MM", ms_until_next_minute)` using the Win32 local clock.
pub fn local_time_hhmm() -> (String, u32) {
    let st = unsafe { GetLocalTime() };
    let text = format!("{:02}:{:02}", st.wHour, st.wMinute);
    let elapsed_ms = (st.wSecond as u32) * 1000 + (st.wMilliseconds as u32);
    let remaining_ms = 60_000u32.saturating_sub(elapsed_ms).clamp(1000, 60_500) + 50;
    (text, remaining_ms)
}

/// Returns `"YYYYMMDD_HHMMSS"` for collision-safe screenshot/ZIP filenames.
pub fn local_datetime_filename_stamp() -> String {
    let st = unsafe { GetLocalTime() };
    format!(
        "{:04}{:02}{:02}_{:02}{:02}{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}
