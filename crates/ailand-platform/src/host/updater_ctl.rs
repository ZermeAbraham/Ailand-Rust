//! End-to-end GitHub Releases auto-updater host controller: check -> download -> SHA-256 verify
//! -> Base64-safe PowerShell self-replace -> relaunch. Separate companion `ailand-guard` releases
//! are published independently in `ZermeAbraham/ailand-guard`.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use ailand_productivity::{
    check_github_release, download_and_verify_update, stage_self_replace_update, UpdateInfo,
};
use ailand_render::UpdateSettingsView;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, PostMessageW};

use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Default)]
pub(crate) struct UpdaterHostState {
    pub pending: Option<UpdateInfo>,
    pub busy: bool,
    pub status_hint: String,
}

impl UpdaterHostState {
    pub(super) fn to_settings_view(&self) -> UpdateSettingsView {
        UpdateSettingsView {
            available_version: self.pending.as_ref().map(|u| u.latest_version.clone()),
            busy: self.busy,
            status_hint: self.status_hint.clone(),
        }
    }
}

fn update_download_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        PathBuf::from(local).join("AilandNative").join("update")
    } else {
        std::env::temp_dir().join("AilandNativeUpdate")
    }
}

struct ResetBusyGuard(Arc<std::sync::atomic::AtomicBool>);

impl Drop for ResetBusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl AppState {
    pub(super) fn spawn_check_updates(&mut self) {
        if self
            .update_check_in_flight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        self.updater_state.busy = true;
        self.updater_state.status_hint = "Buscando actualizaciones…".into();
        let busy = Arc::clone(&self.update_check_in_flight);
        let busy_err = Arc::clone(&self.update_check_in_flight);
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("ailand-updater".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let _g = ResetBusyGuard(busy);
                let res = check_github_release();
                let _ = tx.send(AsyncToast::UpdateCheckReady(res));
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        WM_APP_ASYNC_TOAST,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
        if spawned.is_err() {
            busy_err.store(false, Ordering::Release);
            self.updater_state.busy = false;
            self.updater_state.status_hint = "No se pudo iniciar el hilo de actualización".into();
        }
    }

    pub(super) fn on_update_check_ready(&mut self, res: Result<UpdateInfo, String>) {
        self.updater_state.busy = false;
        let (title, body) = match res {
            Ok(info) if info.is_newer => {
                let ver = info.latest_version.clone();
                let cur = info.current_version.clone();
                let has_sha = info.sha256_url.is_some();
                self.updater_state.pending = Some(info);
                self.updater_state.status_hint = if has_sha {
                    format!("Disponible {ver} (SHA-256) · lista para instalar")
                } else {
                    format!("Disponible {ver} (sin .sha256 en release)")
                };
                (
                    format!("Actualización {ver}"),
                    format!("Actual: v{cur} · Abre Ajustes → Sistema para instalar"),
                )
            }
            Ok(info) => {
                self.updater_state.pending = None;
                let msg = format!("Al día: v{} (último: {})", info.current_version, info.latest_version);
                self.updater_state.status_hint = msg.clone();
                ("Al día".into(), msg)
            }
            Err(e) => {
                self.updater_state.status_hint = e.clone();
                ("Actualizaciones".into(), e)
            }
        };
        if self.settings_win.is_some() {
            self.push_settings_update(body.clone());
        }
        self.trigger_toast(&title, &body, 3.6);
    }

    pub(super) fn spawn_install_pending_update(&mut self) {
        let Some(info) = self.updater_state.pending.clone() else {
            self.push_settings_update("No hay ninguna actualización pendiente".into());
            return;
        };
        if self
            .update_check_in_flight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        let ver = info.latest_version.clone();
        self.updater_state.busy = true;
        self.updater_state.status_hint = format!("Descargando y verificando {ver}…");
        let busy = Arc::clone(&self.update_check_in_flight);
        let busy_err = Arc::clone(&self.update_check_in_flight);
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let spawned = std::thread::Builder::new()
            .name("ailand-upd-install".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let _g = ResetBusyGuard(busy);
                let result = (|| -> Result<(String, PathBuf), String> {
                    let dir = update_download_dir();
                    let exe_path = download_and_verify_update(&info, &dir)?;
                    let script_path = stage_self_replace_update(&exe_path)?;
                    Ok((ver, script_path))
                })();
                let _ = tx.send(AsyncToast::UpdateStaged(result));
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        WM_APP_ASYNC_TOAST,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
        if spawned.is_err() {
            busy_err.store(false, Ordering::Release);
            self.updater_state.busy = false;
            self.updater_state.status_hint = "No se pudo iniciar la descarga".into();
        }
    }

    pub(super) fn on_update_staged(&mut self, res: Result<(String, PathBuf), String>) {
        self.updater_state.busy = false;
        match res {
            Ok((ver, script_path)) => {
                let spawned = Command::new("powershell.exe")
                    .args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-WindowStyle",
                        "Hidden",
                        "-File",
                    ])
                    .arg(&script_path)
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn();
                match spawned {
                    Ok(_) => {
                        self.updater_state.status_hint = format!("Instalando {ver} y reiniciando…");
                        unsafe {
                            let _ = DestroyWindow(self.hwnd);
                        }
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(&script_path);
                        let msg = format!("No se pudo lanzar el instalador: {e}");
                        self.updater_state.status_hint = msg.clone();
                        if self.settings_win.is_some() {
                            self.push_settings_update(msg.clone());
                        }
                        self.trigger_toast("Error al instalar", &msg, 3.6);
                    }
                }
            }
            Err(e) => {
                self.updater_state.status_hint = e.clone();
                if self.settings_win.is_some() {
                    self.push_settings_update(e.clone());
                }
                self.trigger_toast("Error de actualización", &e, 4.0);
            }
        }
    }
}
