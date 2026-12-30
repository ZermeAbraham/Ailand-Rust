//! Host controller for liquid Volume/Brightness OSD and wheel Quick Audio Switcher.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ailand_core::{
    classify_audio_device_icon, friendly_audio_device_short_name, IslandState, OsdKind, OsdState,
    StageMode, ToastData, ToastKind,
};
use ailand_gaming::{list_audio_devices, set_default_audio_device};

use crate::services::{
    parse_brightness_broadcast, toggle_system_render_mute, BrightnessNotifyGuard, OsdEvent,
    OsdMonitor,
};

use super::{AppState, WM_APP_OSD};

const AUDIO_CACHE_TTL: Duration = Duration::from_secs(3);
const WHEEL_AUDIO_DEBOUNCE_MS: u128 = 120;
const OSD_VOL_DURATION_SEC: f32 = 2.0;
const OSD_DEV_DURATION_SEC: f32 = 2.8;

impl AppState {
    pub(super) fn start_osd_monitor(&mut self) {
        if self.demo_mode {
            return;
        }
        if self.osd_monitor.is_none() {
            self.osd_monitor = OsdMonitor::start(self.hwnd.0 as isize, WM_APP_OSD);
        }
        if self.brightness_guard.is_none() {
            self.brightness_initialized = false;
            self.brightness_guard = BrightnessNotifyGuard::register(self.hwnd);
        }
    }

    pub(super) fn stop_osd_monitor(&mut self) {
        self.osd_monitor = None;
        self.brightness_guard = None;
        self.brightness_initialized = false;
    }

    fn can_show_osd(&self) -> bool {
        if self.model.in_game_hidden {
            return false;
        }
        if matches!(
            self.model.state,
            IslandState::Expanded
                | IslandState::QuickAsk
                | IslandState::GameBar
                | IslandState::Onboarding
        ) {
            return false;
        }
        if self.model.state == IslandState::Toast
            && self.model.toast.as_ref().is_some_and(|t| t.kind == ToastKind::Otp)
        {
            return false;
        }
        true
    }

    fn show_or_update_osd(&mut self, osd: OsdState, dur_sec: f32) {
        if !self.can_show_osd() {
            return;
        }
        let already_osd = self.model.state == IslandState::Toast
            && self.model.toast.as_ref().is_some_and(|t| t.kind == ToastKind::Osd);
        if already_osd {
            if let Some(ref mut toast) = self.model.toast {
                toast.total_sec = dur_sec;
                toast.remaining_sec = dur_sec;
                toast.title = osd.title.clone();
                toast.subtitle = osd.subtitle.clone();
            }
            if let Some(ref mut cur) = self.model.osd {
                if cur.kind == osd.kind && matches!(osd.kind, OsdKind::Volume | OsdKind::Brightness) {
                    cur.update_level(osd.level, osd.muted, &osd.title);
                    cur.subtitle = osd.subtitle;
                } else {
                    *cur = osd;
                }
            } else {
                self.model.osd = Some(osd);
            }
            self.sync_anim_timer();
            self.render_now(false);
            return;
        }
        self.active_smart_clip = None;
        self.cancel_hover_timers();
        self.ensure_stage_mode(StageMode::FullStage);
        if !matches!(self.model.state, IslandState::Toast | IslandState::AppLaunch) {
            self.model.return_state = self.model.state;
        }
        self.model.app_launch = None;
        self.model.toast = Some(ToastData::with_kind(
            osd.title.clone(),
            osd.subtitle.clone(),
            dur_sec,
            ToastKind::Osd,
            None,
            None,
        ));
        self.model.osd = Some(osd);
        self.model.transition_to(IslandState::Toast);
        self.render_now(true);
        self.sync_anim_timer();
    }

    fn update_sys_audio(&mut self, level: f32, muted: bool, device_name: &str) {
        self.model.sys_audio.volume = level.clamp(0.0, 1.0);
        self.model.sys_audio.muted = muted;
        if !device_name.is_empty() {
            self.model.sys_audio.device_name = friendly_audio_device_short_name(device_name);
            self.model.sys_audio.device_icon = classify_audio_device_icon(device_name);
        }
    }

    pub(super) fn on_osd_events(&mut self) {
        let events = match self.osd_monitor.as_ref() {
            Some(m) => m.drain(),
            None => return,
        };
        let mut dirty_home = false;
        for ev in events {
            match ev {
                OsdEvent::Initial { level, muted, device_name } => {
                    self.update_sys_audio(level, muted, &device_name);
                    dirty_home = true;
                }
                OsdEvent::Volume { level, muted, device_name } => {
                    self.update_sys_audio(level, muted, &device_name);
                    self.model.liquid_energy = 1.0;
                    if self.model.state == IslandState::Expanded {
                        dirty_home = true;
                    } else {
                        let osd = OsdState::volume(level, muted, device_name);
                        self.show_or_update_osd(osd, OSD_VOL_DURATION_SEC);
                    }
                }
                OsdEvent::DeviceChanged { level, muted, device_name } => {
                    self.cached_audio_at = None;
                    self.update_sys_audio(level, muted, &device_name);
                    let suppressed = self
                        .audio_switch_suppress_until
                        .is_some_and(|until| Instant::now() < until);
                    if self.model.state == IslandState::Expanded {
                        dirty_home = true;
                    } else if !suppressed {
                        let osd = OsdState::audio_device(&device_name, 0, 1);
                        self.show_or_update_osd(osd, OSD_DEV_DURATION_SEC);
                    }
                }
            }
        }
        if dirty_home && self.model.state == IslandState::Expanded && !self.model.in_game_hidden {
            self.render_now(false);
        }
    }

    pub(super) fn on_brightness_broadcast(&mut self, lparam: isize) {
        let Some(pct) = parse_brightness_broadcast(lparam) else {
            return;
        };
        self.model.sys_audio.brightness_pct = Some(pct);
        if !self.brightness_initialized {
            self.brightness_initialized = true;
            return;
        }
        self.model.liquid_energy = 1.0;
        if self.model.state == IslandState::Expanded {
            self.render_now(false);
        } else {
            let osd = OsdState::brightness(pct as f32 / 100.0);
            self.show_or_update_osd(osd, OSD_VOL_DURATION_SEC);
        }
    }

    pub(super) fn adjust_volume_wheel(&mut self, step_up: bool) {
        let delta = if step_up { 0.04 } else { -0.04 };
        if let Some((level, muted, name)) = crate::services::adjust_system_render_volume(delta) {
            self.update_sys_audio(level, muted, &name);
            self.model.liquid_energy = 1.0;
            if self.model.state == IslandState::Expanded {
                self.render_now(false);
            } else {
                self.show_or_update_osd(OsdState::volume(level, muted, name), OSD_VOL_DURATION_SEC);
            }
        }
    }

    pub(super) fn toggle_render_mute_from_home(&mut self) {
        if let Some((level, muted)) = toggle_system_render_mute() {
            self.model.sys_audio.volume = level;
            self.model.sys_audio.muted = muted;
            self.model.liquid_energy = 1.0;
        }
    }

    pub(super) fn cycle_audio_output_from_home(&mut self, step_up: bool) {
        self.cycle_audio_output_inner(step_up, false);
    }

    pub(super) fn cycle_audio_output_wheel(&mut self, step_up: bool) {
        self.cycle_audio_output_inner(step_up, true);
    }

    fn cycle_audio_output_inner(&mut self, step_up: bool, show_osd: bool) {
        if self.last_wheel.elapsed().as_millis() < WHEEL_AUDIO_DEBOUNCE_MS {
            return;
        }
        self.last_wheel = Instant::now();
        self.cancel_hover_open_timer();

        let refresh = self.cached_audio_devices.is_empty()
            || self
                .cached_audio_at
                .is_none_or(|t| t.elapsed() > AUDIO_CACHE_TTL);
        if refresh {
            self.cached_audio_devices = list_audio_devices();
            self.cached_audio_at = Some(Instant::now());
        }
        if self.cached_audio_devices.is_empty() {
            return;
        }
        let len = self.cached_audio_devices.len();
        let cur_idx = self
            .cached_audio_devices
            .iter()
            .position(|(_, _, is_def)| *is_def)
            .unwrap_or(0);
        if len == 1 {
            let name = self.cached_audio_devices[0].1.clone();
            self.update_sys_audio(self.model.sys_audio.volume, self.model.sys_audio.muted, &name);
            if show_osd {
                self.show_or_update_osd(OsdState::audio_device(&name, 0, 1), OSD_DEV_DURATION_SEC);
            }
            return;
        }
        let next_idx = if step_up {
            (cur_idx + len - 1) % len
        } else {
            (cur_idx + 1) % len
        };
        for (i, entry) in self.cached_audio_devices.iter_mut().enumerate() {
            entry.2 = i == next_idx;
        }
        let (target_id, target_name, _) = self.cached_audio_devices[next_idx].clone();
        self.update_sys_audio(self.model.sys_audio.volume, self.model.sys_audio.muted, &target_name);
        if show_osd {
            let osd = OsdState::audio_device(&target_name, next_idx, len);
            self.show_or_update_osd(osd, OSD_DEV_DURATION_SEC);
        }

        self.audio_switch_suppress_until = Some(Instant::now() + Duration::from_millis(900));
        let seq = self.audio_switch_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let seq_ref = Arc::clone(&self.audio_switch_seq);
        let _ = std::thread::Builder::new()
            .name("ailand-audio-sw".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                if seq_ref.load(Ordering::Acquire) == seq {
                    let _ = set_default_audio_device(&target_id, &target_name);
                }
            });
    }

    pub(super) fn handle_osd_click(&mut self) {
        let kind = self.model.osd.as_ref().map(|o| o.kind);
        match kind {
            Some(OsdKind::Volume) => {
                if let Some((level, muted)) = toggle_system_render_mute() {
                    let sub = self
                        .model
                        .osd
                        .as_ref()
                        .map(|o| o.subtitle.clone())
                        .unwrap_or_default();
                    self.show_or_update_osd(OsdState::volume(level, muted, sub), OSD_VOL_DURATION_SEC);
                }
            }
            Some(OsdKind::AudioDevice) => {
                self.last_wheel = Instant::now() - Duration::from_millis(500);
                self.cycle_audio_output_wheel(false);
            }
            _ => self.dismiss_active_toast(),
        }
    }
}
