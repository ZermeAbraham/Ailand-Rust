//! Controller for Phase C event-driven services: AppLaunchHook, WinRT Notifications + OTP
//! bridge, kernel DownloadMonitor, and laptop PowerMonitor.

use std::time::{Duration, Instant};

use ailand_core::{extract_otp_code, format_file_size, IslandState, ToastKind};
use ailand_gaming::{copy_otp_excluded, AppLaunchHook};

use crate::services::{
    DownloadMonitor, NotificationEvent, NotificationService, PowerAlert,
};

use super::{AppState, WM_APP_DOWNLOAD, WM_APP_LAUNCH, WM_APP_NOTIFICATION};

const OTP_TTL: Duration = Duration::from_secs(180);

impl AppState {
    pub(super) fn start_phase_c_services(&mut self) {
        if self.app_launch_hook.is_none() {
            self.app_launch_hook = AppLaunchHook::start(self.hwnd.0 as isize, WM_APP_LAUNCH);
        }
        if self.download_monitor.is_none() {
            self.download_monitor = DownloadMonitor::start(self.hwnd.0 as isize, WM_APP_DOWNLOAD);
        }
        self.sync_notification_service();
    }

    pub(super) fn stop_phase_c_services(&mut self) {
        self.app_launch_hook = None;
        self.download_monitor = None;
        self.notif_service = None;
    }

    pub(super) fn sync_notification_service(&mut self) {
        let want = self.model.settings.mod_notifications && !self.demo_mode;
        if want && self.notif_service.is_none() {
            self.notif_service = NotificationService::start(self.hwnd.0 as isize, WM_APP_NOTIFICATION);
        } else if !want && self.notif_service.is_some() {
            self.notif_service = None;
            self.notif_status = "Desactivado".into();
        }
    }

    pub(super) fn on_app_launch_events(&mut self) {
        let specs = match self.app_launch_hook.as_ref() {
            Some(hook) => hook.drain(),
            None => return,
        };
        if self.model.in_game_hidden
            || matches!(
                self.model.state,
                IslandState::Expanded
                    | IslandState::QuickAsk
                    | IslandState::GameBar
                    | IslandState::Toast
            )
        {
            return;
        }
        if let Some(spec) = specs.into_iter().last() {
            self.cancel_hover_timers();
            self.ensure_stage_mode(ailand_core::StageMode::FullStage);
            self.model.trigger_app_launch(spec);
            let _ = self.render.render(&self.model, true);
            self.sync_anim_timer();
        }
    }

    pub(super) fn on_notification_events(&mut self) {
        let events = match self.notif_service.as_ref() {
            Some(svc) => svc.drain(),
            None => return,
        };
        for ev in events {
            match ev {
                NotificationEvent::Status(msg) => {
                    self.notif_status = msg.clone();
                    if self.settings_win.is_some() {
                        self.push_settings_update(msg);
                    }
                }
                NotificationEvent::Incoming(inc) => {
                    let combined = format!("{} {}", inc.title, inc.body);
                    if self.model.settings.mod_otp {
                        if let Some(code) = extract_otp_code(&inc.app_name, &combined) {
                            let _ = copy_otp_excluded(self.hwnd, &code);
                            self.last_otp = Some((code.clone(), Instant::now()));
                            self.trigger_toast_kind(
                                &format!("OTP copiado · {code}"),
                                &format!("{} (excluido de Win+V)", inc.app_name),
                                4.5,
                                ToastKind::Otp,
                                None,
                                None,
                            );
                            continue;
                        }
                    }
                    if !self.model.in_game_hidden
                        && !matches!(self.model.state, IslandState::GameBar | IslandState::QuickAsk)
                    {
                        let title = if inc.title.trim().is_empty() {
                            inc.app_name.clone()
                        } else {
                            inc.title.clone()
                        };
                        let sub = if inc.body.trim().is_empty() {
                            inc.app_name
                        } else {
                            inc.body
                        };
                        self.trigger_toast_kind(
                            &title,
                            &sub,
                            3.6,
                            ToastKind::Notification,
                            None,
                            None,
                        );
                    }
                }
            }
        }
    }

    pub(super) fn on_download_events(&mut self) {
        let items = match self.download_monitor.as_ref() {
            Some(mon) => mon.drain(),
            None => return,
        };
        for item in items {
            let size = format_file_size(item.size_bytes);
            let added_to_shelf = if self.model.settings.mod_shelf {
                let p = std::path::PathBuf::from(&item.full_path);
                let ok = self.shelf.add_files(&[p], true) > 0;
                if ok {
                    self.demo_mode = false;
                    self.sync_shelf_items();
                }
                ok
            } else {
                false
            };
            let sub = if added_to_shelf {
                format!("{size} · Añadido al Estante · Clic para abrir")
            } else {
                format!("{size} · Clic para abrir")
            };
            self.trigger_toast_kind(
                &format!("Descarga · {}", item.file_name),
                &sub,
                4.2,
                ToastKind::Download,
                None,
                Some(item.full_path),
            );
        }
    }

    pub(super) fn on_power_broadcast(&mut self) {
        let Some(alert) = self.power_monitor.on_power_broadcast() else {
            return;
        };
        let (title, sub, col) = match alert {
            PowerAlert::PluggedIn(pct) => (
                "Cargador conectado".to_string(),
                format!("Cargando · {pct}%"),
                Some(ailand_core::ColorRgba::from_hex(0x4ADE80, 1.0)),
            ),
            PowerAlert::OnBattery(pct) => (
                "Modo batería".to_string(),
                format!("Restante · {pct}%"),
                Some(ailand_core::ColorRgba::from_hex(0xFBBF24, 1.0)),
            ),
            PowerAlert::LowBattery(pct) => (
                "Batería baja".to_string(),
                format!("Conecta el cargador · {pct}%"),
                Some(ailand_core::ColorRgba::from_hex(0xFB923C, 1.0)),
            ),
            PowerAlert::CriticalBattery(pct) => (
                "Batería crítica".to_string(),
                format!("Queda {pct}% de batería"),
                Some(ailand_core::ColorRgba::from_hex(0xF87171, 1.0)),
            ),
        };
        self.trigger_toast_kind(&title, &sub, 3.6, ToastKind::Power, col, None);
    }

    pub(super) fn paste_last_otp(&mut self) {
        if let Some((code, at)) = self.last_otp.clone() {
            if at.elapsed() <= OTP_TTL {
                let ok = copy_otp_excluded(self.hwnd, &code);
                if ok {
                    self.trigger_toast_kind(
                        &format!("OTP listo · {code}"),
                        "Copiado al portapapeles (excluido de Win+V)",
                        2.8,
                        ToastKind::Otp,
                        None,
                        None,
                    );
                    return;
                }
            } else {
                self.last_otp = None;
            }
        }
        self.trigger_toast_kind(
            "Lector OTP",
            "No hay código OTP reciente (últimos 3 min)",
            2.4,
            ToastKind::Otp,
            None,
            None,
        );
    }
}
