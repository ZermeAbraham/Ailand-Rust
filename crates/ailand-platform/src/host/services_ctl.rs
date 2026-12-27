//! Controller for event-driven services: AppLaunchHook, WinRT Notifications (hybrid MSIX +
//! unpackaged fallback), native SChannel IMAP IDLE watcher, instant OTP auto-paste banner,
//! kernel DownloadMonitor, and laptop PowerMonitor. All optional modules respect strict gating.

use std::time::{Duration, Instant};

use ailand_core::{
    diagnose_otp_extraction, format_file_size, is_mail_or_bridge_app, text_has_otp_anchor,
    ColorRgba, IslandState, ToastData, ToastKind,
};
use ailand_gaming::{
    capture_foreground_hwnd, copy_otp_excluded, paste_otp_into_window, AppLaunchHook,
};
use ailand_productivity::{ImapConfig, ImapEvent, ImapOtpWatcher};

use crate::services::{DownloadMonitor, NotificationEvent, NotificationService, PowerAlert};
use crate::telemetry::local_time_hhmm;

use super::{AppState, WM_APP_DOWNLOAD, WM_APP_IMAP, WM_APP_LAUNCH, WM_APP_NOTIFICATION};

const OTP_TTL: Duration = Duration::from_secs(30);
pub(super) const SECRET_IMAP_PASS: &str = "otp_imap_password";

#[derive(Debug, Clone)]
pub(crate) struct ActiveOtp {
    pub(super) code: String,
    pub(super) target_hwnd: isize,
    pub(super) detected_at: Instant,
}

impl AppState {
    pub(super) fn start_phase_c_services(&mut self) {
        if self.app_launch_hook.is_none() {
            self.app_launch_hook = AppLaunchHook::start(self.hwnd.0 as isize, WM_APP_LAUNCH);
        }
        self.sync_download_monitor();
        self.sync_notification_service();
        self.sync_imap_watcher();
    }

    pub(super) fn stop_phase_c_services(&mut self) {
        self.app_launch_hook = None;
        self.download_monitor = None;
        self.notif_service = None;
        self.imap_watcher = None;
        self.active_otp = None;
    }

    pub(super) fn sync_download_monitor(&mut self) {
        let want = self.model.settings.mod_shelf && !self.demo_mode;
        if want && self.download_monitor.is_none() {
            self.download_monitor = DownloadMonitor::start(self.hwnd.0 as isize, WM_APP_DOWNLOAD);
        } else if !want && self.download_monitor.is_some() {
            self.download_monitor = None;
        }
    }

    pub(super) fn sync_notification_service(&mut self) {
        let want = self.model.settings.mod_notifications && !self.demo_mode;
        if want && self.notif_service.is_none() {
            self.otp_diag.permission = "Verificando…".into();
            self.notif_service =
                NotificationService::start(self.hwnd.0 as isize, WM_APP_NOTIFICATION);
        } else if !want && self.notif_service.is_some() {
            self.notif_service = None;
            self.notif_status = "Desactivado".into();
            self.otp_diag.permission = "Desactivado".into();
        }
    }

    pub(super) fn sync_imap_watcher(&mut self) {
        let s = &self.model.settings;
        let want = s.mod_otp && s.imap_enabled && !self.demo_mode && !s.imap_email.trim().is_empty();
        if !want {
            if self.imap_watcher.is_some() {
                self.imap_watcher = None;
                self.otp_diag.imap_status = "Desactivado".into();
            }
            return;
        }
        let host = s.imap_host.trim().to_string();
        let email = s.imap_email.trim().to_string();
        let provider = s.imap_provider.clone();
        let port = s.imap_port;
        let password = self
            .ensure_storage()
            .and_then(|db| db.get_secret(SECRET_IMAP_PASS))
            .unwrap_or_default();
        if host.is_empty() || password.is_empty() {
            self.imap_watcher = None;
            self.otp_diag.imap_status = "Falta contraseña de app".into();
            return;
        }
        // Recreate cleanly with latest settings.
        self.imap_watcher = None;
        let cfg = ImapConfig {
            provider,
            host,
            port,
            email,
            password,
        };
        self.otp_diag.imap_status = "Conectando…".into();
        self.imap_watcher = Some(ImapOtpWatcher::start(
            cfg,
            self.hwnd.0 as isize,
            WM_APP_IMAP,
        ));
    }

    pub(super) fn suspend_otp_services(&self, suspended: bool) {
        if let Some(ref svc) = self.notif_service {
            svc.set_suspended(suspended);
        }
        if let Some(ref im) = self.imap_watcher {
            im.set_suspended(suspended);
        }
    }

    fn refresh_otp_diag_in_settings(&mut self) {
        if self.settings_win.is_some() {
            let msg = self.otp_diag.outcome.clone();
            self.push_settings_update(msg);
        }
    }

    fn show_interactive_otp_banner(&mut self, code: &str, source_label: &str, target_hwnd: isize) {
        let _ = copy_otp_excluded(self.hwnd, code);
        self.active_otp = Some(ActiveOtp {
            code: code.to_string(),
            target_hwnd,
            detected_at: Instant::now(),
        });
        if self.model.in_game_hidden || self.model.state == IslandState::GameBar {
            return;
        }
        self.cancel_hover_timers();
        self.ensure_stage_mode(ailand_core::StageMode::FullStage);
        if !matches!(self.model.state, IslandState::Toast | IslandState::AppLaunch) {
            self.model.return_state = self.model.state;
        }
        self.model.app_launch = None;
        self.model.toast = Some(
            ToastData::with_kind(
                format!("OTP · {code}"),
                format!("{source_label} · Excluido de Win+V"),
                OTP_TTL.as_secs_f32(),
                ToastKind::Otp,
                None,
                None,
            )
            .with_action_label("Pegar"),
        );
        self.model.transition_to(IslandState::Toast);
        let _ = self.render.render(&self.model, true);
        self.sync_anim_timer();
    }

    pub(super) fn trigger_demo_otp_banner(&mut self) {
        let fg = capture_foreground_hwnd();
        self.otp_diag.channel = "demo".into();
        self.otp_diag.source_app = "Prueba OTP".into();
        self.otp_diag.allowed_source = Some(true);
        self.otp_diag.outcome = "Código demo activo (30 s)".into();
        self.otp_diag.timestamp = local_time_hhmm().0;
        self.show_interactive_otp_banner("482910", "Prueba local", fg);
    }

    fn process_otp_candidate(
        &mut self,
        channel: &str,
        aumid: &str,
        app_name: &str,
        title: &str,
        body: &str,
    ) -> bool {
        if !self.model.settings.mod_otp {
            return false;
        }
        let app_hint = if aumid.is_empty() { app_name } else { aumid };
        let combined = format!("{title} {body}");
        let (code_opt, reason) = diagnose_otp_extraction(
            app_hint,
            &combined,
            self.model.settings.otp_allow_any_app,
        );
        self.otp_diag.channel = channel.into();
        self.otp_diag.source_app = app_name.chars().take(48).collect();
        self.otp_diag.allowed_source = Some(reason != "App fuera de la lista permitida");
        self.otp_diag.timestamp = local_time_hhmm().0;

        if let Some(code) = code_opt {
            // Avoid re-alerting the exact same active OTP.
            if self
                .active_otp
                .as_ref()
                .is_some_and(|a| a.code == code && a.detected_at.elapsed() < OTP_TTL)
            {
                self.otp_diag.outcome = "Duplicado reciente (ya visible)".into();
                self.refresh_otp_diag_in_settings();
                return true;
            }
            self.otp_diag.outcome = reason.into();
            let fg = capture_foreground_hwnd();
            self.show_interactive_otp_banner(&code, app_name, fg);
            self.refresh_otp_diag_in_settings();
            return true;
        }

        let mut note = reason.to_string();
        if channel == "notification" {
            if let Some(ref im) = self.imap_watcher {
                if im.is_connected()
                    && (is_mail_or_bridge_app(app_hint) || text_has_otp_anchor(&combined))
                {
                    im.trigger_instant_check();
                    note.push_str(" · Revisando IMAP");
                }
            }
        }
        self.otp_diag.outcome = note;
        self.refresh_otp_diag_in_settings();
        false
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
                NotificationEvent::AccessStatus(lbl) => {
                    self.otp_diag.permission = lbl;
                    self.refresh_otp_diag_in_settings();
                }
                NotificationEvent::Status(msg) => {
                    self.notif_status = msg.clone();
                    if self.settings_win.is_some() {
                        self.push_settings_update(msg);
                    }
                }
                NotificationEvent::Incoming(inc) => {
                    if self.process_otp_candidate(
                        "notification",
                        &inc.aumid,
                        &inc.app_name,
                        &inc.title,
                        &inc.body,
                    ) {
                        continue;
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

    pub(super) fn on_imap_events(&mut self) {
        let events = match self.imap_watcher.as_ref() {
            Some(w) => w.drain(),
            None => return,
        };
        for ev in events {
            match ev {
                ImapEvent::Status { text, .. } => {
                    self.otp_diag.imap_status = text.clone();
                    if self.settings_win.is_some() {
                        self.push_settings_update(text);
                    }
                }
                ImapEvent::EmailArrived {
                    source,
                    subject,
                    body,
                } => {
                    let display_src = source
                        .strip_prefix("imap_email:")
                        .unwrap_or("Correo IMAP");
                    let _ = self.process_otp_candidate(
                        "imap",
                        "imap_email",
                        display_src,
                        &subject,
                        &body,
                    );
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
                Some(ColorRgba::from_hex(0x4ADE80, 1.0)),
            ),
            PowerAlert::OnBattery(pct) => (
                "Modo batería".to_string(),
                format!("Restante · {pct}%"),
                Some(ColorRgba::from_hex(0xFBBF24, 1.0)),
            ),
            PowerAlert::LowBattery(pct) => (
                "Batería baja".to_string(),
                format!("Conecta el cargador · {pct}%"),
                Some(ColorRgba::from_hex(0xFB923C, 1.0)),
            ),
            PowerAlert::CriticalBattery(pct) => (
                "Batería crítica".to_string(),
                format!("Queda {pct}% de batería"),
                Some(ColorRgba::from_hex(0xF87171, 1.0)),
            ),
        };
        self.trigger_toast_kind(&title, &sub, 3.6, ToastKind::Power, col, None);
    }

    pub(super) fn paste_active_otp_now(&mut self) {
        if let Some(otp) = self.active_otp.take() {
            if otp.detected_at.elapsed() <= OTP_TTL {
                let target = if otp.target_hwnd != 0 {
                    otp.target_hwnd
                } else {
                    capture_foreground_hwnd()
                };
                let ok = paste_otp_into_window(self.hwnd, target, &otp.code);
                let (t, s) = if ok {
                    ("OTP pegado", "Portapapeles anterior restaurado")
                } else {
                    ("OTP copiado", "Pégalo manualmente con Ctrl+V")
                };
                self.trigger_toast_kind(t, s, 2.0, ToastKind::Otp, None, None);
                return;
            }
        }
        self.trigger_toast_kind(
            "Lector OTP",
            "No hay código OTP activo (expira a los 30 s)",
            2.2,
            ToastKind::Otp,
            None,
            None,
        );
    }

    pub(super) fn paste_last_otp(&mut self) {
        self.paste_active_otp_now();
    }
}
