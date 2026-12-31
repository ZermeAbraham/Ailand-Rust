//! OTP & Notification controller: WinRT Notifications (hybrid MSIX + unpackaged fallback),
//! native SChannel IMAP IDLE watcher, and RAM-only instant OTP auto-paste banner.

use std::time::{Duration, Instant};

use ailand_core::{
    diagnose_otp_extraction, is_mail_or_bridge_app, sha256_hex, text_has_otp_anchor, IslandState,
    ToastData, ToastKind,
};
use ailand_gaming::{capture_foreground_hwnd, paste_otp_into_window};
use ailand_productivity::{ImapConfig, ImapEvent, ImapOtpWatcher};

use crate::services::{NotificationEvent, NotificationService};
use crate::telemetry::local_time_hhmm;

use super::{AppState, WM_APP_IMAP, WM_APP_NOTIFICATION};

const OTP_TTL: Duration = Duration::from_secs(30);
const OTP_DEDUP_TTL: Duration = Duration::from_secs(60);
const OTP_DEDUP_CAP: usize = 64;
pub(super) const SECRET_IMAP_PASS: &str = "otp_imap_password";

fn imap_cursor_key(host: &str, email: &str) -> String {
    let digest = sha256_hex(format!("{}:{}", host.trim().to_ascii_lowercase(), email.trim().to_ascii_lowercase()).as_bytes());
    format!("imap_cursor_{}", &digest[..16])
}

fn parse_imap_cursor(raw: &str) -> (Option<u64>, Option<u64>) {
    let Some((uv_s, lu_s)) = raw.split_once(':') else {
        return (None, None);
    };
    let uv = uv_s.parse::<u64>().ok().filter(|&v| v > 0);
    let lu = lu_s.parse::<u64>().ok().filter(|&v| v > 0);
    (uv, lu)
}

#[derive(Debug, Clone)]
pub(crate) struct ActiveOtp {
    pub(super) code: String,
    pub(super) target_hwnd: isize,
    pub(super) detected_at: Instant,
}

impl AppState {
    pub(super) fn start_phase_c_services(&mut self) {
        self.sync_app_launch_hook();
        self.sync_download_monitor();
        self.sync_notification_service();
        self.sync_imap_watcher();
    }

    pub(super) fn stop_phase_c_services(&mut self) {
        self.app_launch_hook = None;
        self.download_monitor = None;
        self.steam_dl_monitor = None;
        self.notif_service = None;
        ailand_gaming::set_foreground_wake_event(0);
        self.imap_watcher = None;
        self.active_otp = None;
    }

    pub(super) fn sync_notification_service(&mut self) {
        let want_general = self.model.effective_mod_notifications();
        let want_otp_win = self.model.settings.mod_otp && self.model.settings.otp_windows_notifications;
        let want = (want_general || want_otp_win) && !self.demo_mode;
        let fast = want_otp_win;
        if want {
            if let Some(ref svc) = self.notif_service {
                svc.set_fast_poll(fast);
            } else {
                self.otp_diag.permission = "Verificando…".into();
                self.notif_service =
                    NotificationService::start(self.hwnd.0 as isize, WM_APP_NOTIFICATION, fast);
            }
        } else if self.notif_service.is_some() {
            self.notif_service = None;
            let status = if self.model.settings.mod_otp && self.model.settings.imap_enabled {
                "Desactivado (solo IMAP)"
            } else {
                "Desactivado"
            };
            self.notif_status = status.into();
            self.otp_diag.permission = status.into();
        }
    }

    pub(super) fn sync_imap_watcher(&mut self) {
        let s = &self.model.settings;
        let want = s.mod_otp && s.imap_enabled && !self.demo_mode && !s.imap_email.trim().is_empty();
        if !want {
            if self.imap_watcher.is_some() {
                ailand_gaming::set_foreground_wake_event(0);
                self.imap_watcher = None;
                self.otp_diag.imap_status = "Desactivado".into();
                self.sync_foreground_tracker();
            }
            return;
        }
        let host = s.imap_host.trim().to_string();
        let email = s.imap_email.trim().to_string();
        let provider = s.imap_provider.clone();
        let port = s.imap_port;
        let (password, initial_uidvalidity, initial_last_uid) = match self.ensure_storage() {
            Some(db) => {
                let pw = db.get_secret(SECRET_IMAP_PASS).unwrap_or_default();
                let key = imap_cursor_key(&host, &email);
                let (uv, lu) = db
                    .get_setting(&key)
                    .map(|raw| parse_imap_cursor(&raw))
                    .unwrap_or((None, None));
                (pw, uv, lu)
            }
            None => (String::new(), None, None),
        };
        if host.is_empty() || password.is_empty() {
            ailand_gaming::set_foreground_wake_event(0);
            self.imap_watcher = None;
            self.otp_diag.imap_status = "Falta contraseña de app".into();
            self.sync_foreground_tracker();
            return;
        }
        ailand_gaming::set_foreground_wake_event(0);
        self.imap_watcher = None;
        let cfg = ImapConfig {
            provider,
            host,
            port,
            email,
            password,
            initial_uidvalidity,
            initial_last_uid,
        };
        self.otp_diag.imap_status = "Conectando…".into();
        let watcher = ImapOtpWatcher::start(cfg, self.hwnd.0 as isize, WM_APP_IMAP);
        ailand_gaming::set_foreground_wake_event(watcher.wake_event_raw());
        self.imap_watcher = Some(watcher);
        self.sync_foreground_tracker();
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
        self.active_otp = Some(ActiveOtp {
            code: code.to_string(),
            target_hwnd,
            detected_at: Instant::now(),
        });
        if self.model.in_game_hidden || self.model.state == IslandState::GameBar {
            return;
        }
        self.leave_active_modal_state(IslandState::Toast);
        self.cancel_hover_timers();
        self.ensure_stage_mode(ailand_core::StageMode::FullStage);
        if !matches!(self.model.state, IslandState::Toast | IslandState::AppLaunch) {
            self.model.return_state = self.model.state;
        }
        self.model.app_launch = None;
        self.model.toast = Some(
            ToastData::with_kind(
                format!("OTP · {code}"),
                format!("{source_label} · Solo en RAM · Clic Pegar"),
                OTP_TTL.as_secs_f32(),
                ToastKind::Otp,
                None,
                None,
            )
            .with_action_label("Pegar"),
        );
        self.model.transition_to(IslandState::Toast);
        self.render_now(true);
        self.sync_anim_timer();
        self.refresh_click_through_at_cursor();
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
            app_hint, &combined, self.model.settings.otp_allow_any_app,
        );
        self.otp_diag.channel = channel.into();
        self.otp_diag.source_app = app_name.chars().take(48).collect();
        self.otp_diag.allowed_source = Some(reason != "App fuera de la lista permitida");
        self.otp_diag.timestamp = local_time_hhmm().0;

        if let Some(code) = code_opt {
            let now = Instant::now();
            self.recent_otp_hashes.retain(|(_, t)| now.duration_since(*t) < OTP_DEDUP_TTL);
            let digest = sha256_hex(format!("ailand-otp:{code}").as_bytes());
            if self.recent_otp_hashes.iter().any(|(h, _)| h == &digest) {
                self.otp_diag.outcome = "Duplicado reciente (ya detectado)".into();
                self.refresh_otp_diag_in_settings();
                return true;
            }
            if self.recent_otp_hashes.len() >= OTP_DEDUP_CAP {
                self.recent_otp_hashes.remove(0);
            }
            self.recent_otp_hashes.push((digest, now));
            self.otp_diag.outcome = reason.into();
            let fg = capture_foreground_hwnd();
            self.show_interactive_otp_banner(&code, app_name, fg);
            self.refresh_otp_diag_in_settings();
            return true;
        }

        let mut note = reason.to_string();
        if channel == "notification" {
            if let Some(ref im) = self.imap_watcher {
                if im.is_connected() && (is_mail_or_bridge_app(app_hint) || text_has_otp_anchor(&combined)) {
                    im.trigger_instant_check();
                    note.push_str(" · Revisando IMAP");
                }
            }
        }
        self.otp_diag.outcome = note;
        self.refresh_otp_diag_in_settings();
        false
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
                    if self.model.settings.mod_otp
                        && self.model.settings.otp_windows_notifications
                        && self.process_otp_candidate("notification", &inc.aumid, &inc.app_name, &inc.title, &inc.body)
                    {
                        continue;
                    }
                    if !self.model.effective_mod_notifications() {
                        continue;
                    }
                    if !self.model.in_game_hidden
                        && !matches!(self.model.state, IslandState::GameBar | IslandState::QuickAsk)
                    {
                        let title = if inc.title.trim().is_empty() { inc.app_name.clone() } else { inc.title.clone() };
                        let sub = if inc.body.trim().is_empty() { inc.app_name } else { inc.body };
                        self.trigger_toast_kind(&title, &sub, 3.6, ToastKind::Notification, None, None);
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
                ImapEvent::EmailArrived { source, subject, body } => {
                    let display_src = source.strip_prefix("imap_email:").unwrap_or("Correo IMAP");
                    let _ = self.process_otp_candidate("imap", "imap_email", display_src, &subject, &body);
                }
                ImapEvent::CursorUpdated { uidvalidity, last_uid } => {
                    let key = imap_cursor_key(&self.model.settings.imap_host, &self.model.settings.imap_email);
                    if let Some(db) = self.ensure_storage() {
                        db.set_setting(&key, &format!("{uidvalidity}:{last_uid}"));
                    }
                }
            }
        }
    }

    pub(super) fn paste_active_otp_now(&mut self) {
        if let Some(otp) = self.active_otp.take() {
            if otp.detected_at.elapsed() <= OTP_TTL {
                let target = if otp.target_hwnd != 0 { otp.target_hwnd } else { capture_foreground_hwnd() };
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
            "Lector OTP", "No hay código OTP activo (expira a los 30 s)", 2.2, ToastKind::Otp, None, None,
        );
    }

    pub(super) fn paste_last_otp(&mut self) {
        self.paste_active_otp_now();
    }
}
