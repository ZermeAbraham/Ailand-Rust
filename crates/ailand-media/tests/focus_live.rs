use std::process::Command;
use std::time::{Duration, Instant};

use ailand_media::focus_media_app_window;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    PostMessageW, ShowWindow, SW_MINIMIZE, WM_CLOSE,
};

#[test]
#[ignore = "Launches a temporary minimized charmap.exe window to verify live Win32 focus restore"]
fn restores_and_focuses_minimized_app_window() {
    let mut child = Command::new("charmap.exe")
        .spawn()
        .expect("spawn charmap.exe");
    let pid = child.id();

    let find_hwnd = || -> Option<HWND> {
        unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
            let mut p = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut p)) };
            let target = unsafe { &mut *(lparam.0 as *mut (u32, HWND)) };
            if p == target.0 && unsafe { IsWindowVisible(hwnd).as_bool() } {
                target.1 = hwnd;
                return windows::core::BOOL(0);
            }
            windows::core::BOOL(1)
        }
        let mut state = (pid, HWND::default());
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM((&mut state as *mut (u32, HWND)) as isize));
        }
        (!state.1.0.is_null()).then_some(state.1)
    };

    let deadline = Instant::now() + Duration::from_secs(5);
    let hwnd = loop {
        if let Some(h) = find_hwnd() {
            break h;
        }
        assert!(Instant::now() < deadline, "charmap window did not appear");
        std::thread::sleep(Duration::from_millis(50));
    };

    unsafe {
        let _ = ShowWindow(hwnd, SW_MINIMIZE);
    }
    std::thread::sleep(Duration::from_millis(250));
    assert!(unsafe { IsIconic(hwnd).as_bool() }, "window should start minimized");

    let ok = focus_media_app_window("charmap.exe", "", "");
    std::thread::sleep(Duration::from_millis(250));
    let still_iconic = unsafe { IsIconic(hwnd).as_bool() };
    let fg_hwnd = unsafe { GetForegroundWindow() };

    let mut fg_pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg_hwnd, Some(&mut fg_pid)) };

    // Clean up charmap before assertions
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    std::thread::sleep(Duration::from_millis(150));
    let _ = child.kill();
    let _ = child.wait();

    assert!(ok, "focus_media_app_window returned false for minimized charmap.exe");
    assert!(!still_iconic, "minimized charmap window was not restored");
    assert_eq!(fg_pid, pid, "charmap did not become foreground window (fg_pid={fg_pid}, expected={pid})");
}
