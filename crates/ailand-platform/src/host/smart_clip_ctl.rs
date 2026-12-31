//! Host controller for the 100% local, zero-latency Smart Pill contextual clipboard banner.

use std::time::{SystemTime, UNIX_EPOCH};

use ailand_core::{
    analyze_clipboard_smart, IslandState, SmartClipAction, StageMode, ToastData, ToastKind,
};
use ailand_productivity::ShelfService;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};

use super::AppState;

const SMART_CLIP_DURATION_SEC: f32 = 5.5;

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn systemtime_to_minutes(st: SYSTEMTIME) -> i64 {
    let days = days_from_civil(st.wYear as i64, st.wMonth as i64, st.wDay as i64);
    days * 1440 + (st.wHour as i64) * 60 + (st.wMinute as i64)
}

fn local_tz_offset_minutes() -> i32 {
    let local = unsafe { GetLocalTime() };
    let utc = unsafe { GetSystemTime() };
    (systemtime_to_minutes(local) - systemtime_to_minutes(utc)) as i32
}

impl AppState {
    pub(super) fn try_trigger_smart_clip(&mut self, text: &str) {
        if self.model.in_game_hidden || self.clipboard.is_incognito() {
            return;
        }
        let allowed_state = matches!(self.model.state, IslandState::Compact | IslandState::Peek)
            || (self.model.state == IslandState::Toast
                && self
                    .model
                    .toast
                    .as_ref()
                    .is_some_and(|t| t.kind != ToastKind::Otp));
        if !allowed_state {
            return;
        }
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let tz_min = local_tz_offset_minutes();
        let Some(suggestion) = analyze_clipboard_smart(text, now_unix, tz_min, |path| {
            std::fs::metadata(path).ok().map(|m| m.is_dir())
        }) else {
            return;
        };

        self.active_smart_clip = Some(suggestion.clone());
        self.leave_active_modal_state(IslandState::Toast);
        self.cancel_hover_timers();
        self.cancel_peek_dwell();
        self.model.peek_hover_wake = false;
        self.peek_rearm_needed = false;
        self.peek_in_hitbox = false;
        self.peek_prox_active = false;
        self.ensure_stage_mode(StageMode::FullStage);
        if !matches!(self.model.state, IslandState::Toast | IslandState::AppLaunch) {
            self.model.return_state = self.model.state;
        }
        self.model.app_launch = None;
        self.model.osd = None;
        let subtitle = if suggestion.subtitle.chars().count() <= 38 {
            format!("{} · Clic der. cerrar", suggestion.subtitle)
        } else {
            suggestion.subtitle.clone()
        };
        self.model.toast = Some(
            ToastData::with_kind(
                suggestion.title,
                subtitle,
                SMART_CLIP_DURATION_SEC,
                ToastKind::SmartClip,
                Some(suggestion.accent),
                None,
            )
            .with_action_label(suggestion.action_label)
            .with_swatch(suggestion.swatch),
        );
        self.model.transition_to(IslandState::Toast);
        self.render_now(true);
        self.sync_anim_timer();
        self.refresh_click_through_at_cursor();
    }

    pub(super) fn execute_active_smart_clip(&mut self) {
        let Some(suggestion) = self.active_smart_clip.take() else {
            self.dismiss_active_toast();
            return;
        };
        match suggestion.action {
            SmartClipAction::CopyText(value) => {
                if self.clipboard.copy_text_to_clipboard(self.hwnd, &value) {
                    self.trigger_toast("Smart Pill", "Resultado copiado al portapapeles", 1.5);
                } else {
                    self.dismiss_active_toast();
                }
            }
            SmartClipAction::OpenPath(path) => {
                ShelfService::open_item(&path);
                let back = self.idle_return_state();
                self.transition_to(back);
            }
            SmartClipAction::OpenUrl(url) => {
                let low = url.to_ascii_lowercase();
                if low.starts_with("http://") || low.starts_with("https://") || low.starts_with("mailto:") {
                    ShelfService::open_url(&url);
                }
                let back = self.idle_return_state();
                self.transition_to(back);
            }
            SmartClipAction::SendToQuickAsk(query) => {
                self.open_quick_ask_and_submit(&query);
            }
            SmartClipAction::TranslateToSpanish(text) => {
                let prompt = format!(
                    "Traduce al español natural y claro (responde solo con la traducción):\n\n{text}"
                );
                self.open_quick_ask_and_submit(&prompt);
            }
        }
    }
}
