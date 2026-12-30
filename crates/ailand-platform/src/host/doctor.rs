//! Read-only system health diagnostics (`--doctor`), console attach helper, and crash log.
//! Never prints, logs, or exposes API keys, passwords, emails, or OTP codes.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

/// Attaches stdout/stderr to the invoking console when run from a terminal (`windows` subsystem).
pub fn attach_parent_console() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// Returns `%LOCALAPPDATA%\AilandNative\ailand-error.log`.
pub fn error_log_path() -> PathBuf {
    let base = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    base.join("AilandNative").join("ailand-error.log")
}

/// Appends a timestamped error or panic entry to `ailand-error.log`.
pub fn append_error_log(kind: &str, message: &str) {
    let path = error_log_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(
            f,
            "[{ts}] v{} {kind}: {}",
            ailand_productivity::APP_VERSION,
            message.replace(['\r', '\n'], " ")
        );
    }
}

/// Shows a fatal startup error dialog in release builds where stderr is detached.
pub fn show_fatal_error_dialog(message: &str) {
    let path = error_log_path();
    let full = format!("{message}\n\nLog: {}", path.display());
    let wide = HSTRING::from(full);
    unsafe {
        let _ = MessageBoxW(None, PCWSTR(wide.as_ptr()), w!("Ailand Native"), MB_OK | MB_ICONERROR);
    }
}

/// Runs a safe read-only health check across storage, DPAPI, displays, media, gaming, and guard.
pub(super) fn run_doctor() -> String {
    let mut lines = Vec::with_capacity(14);
    let version = ailand_productivity::APP_VERSION;
    let cur_exe = env::current_exe().ok();
    let local_app = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let stable_exe = local_app
        .as_ref()
        .map(|b| b.join("AilandNative").join("ailand.exe"));
    let is_stable = match (&cur_exe, &stable_exe) {
        (Some(a), Some(b)) => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
        _ => false,
    };

    lines.push(format!("AILAND_DOCTOR | version=v{version}"));
    lines.push(format!(
        "BIN | path={} | stable_install={is_stable}",
        cur_exe.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "unknown".into())
    ));
    lines.push(format!(
        "UPDATER | ed25519_pubkey_embedded={}",
        ailand_productivity::has_embedded_release_pubkey()
    ));

    // Storage & DPAPI presence (never reveals values)
    match ailand_storage::Storage::open_default() {
        Some(db) => {
            let g_ok = db.has_secret("gemini_api_key");
            let i_ok = db.has_secret("otp_imap_password");
            let d_ok = db.has_secret("discord_client_secret");
            let settings_ok = db
                .get_setting("app_settings")
                .and_then(|raw| ailand_core::AppSettings::from_json(&raw))
                .is_some();
            lines.push(format!(
                "STORAGE | ok=true | settings_valid={settings_ok} | dpapi_gemini={g_ok} dpapi_imap={i_ok} dpapi_discord={d_ok}"
            ));
        }
        None => lines.push("STORAGE | ok=false | detail=No se pudo abrir cache.db".into()),
    }

    // Monitors & DPI
    let monitors = crate::monitor::enumerate_monitors();
    let mon_summary: Vec<String> = monitors
        .iter()
        .enumerate()
        .map(|(i, m)| {
            format!(
                "#{}:{}x{}@{:.0}dpi",
                i + 1,
                m.screen.width,
                m.screen.height,
                m.dpi
            )
        })
        .collect();
    lines.push(format!(
        "DISPLAY | count={} | {}",
        monitors.len(),
        mon_summary.join(",")
    ));

    // Gamepads
    match ailand_gaming::GamepadInput::try_load() {
        Some(gp) => lines.push(format!("GAMEPAD | ok=true | {}", gp.connected_summary())),
        None => lines.push("GAMEPAD | ok=false | detail=Sin backends".into()),
    }

    // Notifications DB presence
    let wpn_exists = local_app
        .as_ref()
        .map(|b| {
            b.join("Microsoft")
                .join("Windows")
                .join("Notifications")
                .join("wpndatabase.db")
                .is_file()
        })
        .unwrap_or(false);
    lines.push(format!("NOTIFICATIONS | wpndatabase_present={wpn_exists}"));

    // ailand-guard IPC state
    let guard_state = local_app
        .as_ref()
        .map(|b| b.join("AilandGuard").join("state.json"))
        .filter(|p| p.is_file())
        .and_then(|p| fs::read_to_string(p).ok());
    match guard_state.and_then(|raw| ailand_core::parse_guard_state_json(&raw)) {
        Some(st) => lines.push(format!(
            "GUARD | present=true | seq={} | in_game={} | smooth_running={}",
            st.seq, st.in_game, st.smooth_running
        )),
        None => lines.push("GUARD | present=false".into()),
    }

    // Autostart
    lines.push(format!(
        "AUTOSTART | enabled={}",
        crate::services::is_startup_enabled()
    ));

    // Privacy (read-only)
    let (mic_apps, cam_apps) = crate::services::scan_current_privacy_apps();
    let (has_mic, mic_muted) = crate::services::query_system_mic_mute();
    lines.push(format!(
        "PRIVACY | has_mic={has_mic} | mic_muted={mic_muted} | mic_apps={} | cam_apps={}",
        mic_apps.len(),
        cam_apps.len()
    ));

    // Memory snapshot
    let mem = crate::telemetry::sample_memory();
    lines.push(format!(
        "MEMORY | ws_mb={:.1} | private_mb={:.1}",
        mem.working_set_mb, mem.private_mb
    ));

    lines.join("\n")
}
