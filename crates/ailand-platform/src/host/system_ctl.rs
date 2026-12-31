//! System event controllers: gated `AppLaunchHook`, kernel `DownloadMonitor`, and `PowerMonitor`.

use ailand_core::{format_file_size, ColorRgba, IslandState, ToastKind};
use ailand_gaming::AppLaunchHook;

use crate::services::{DownloadEvent, DownloadMonitor, PowerAlert, SteamDownloadEvent, SteamDownloadMonitor};

use super::{AppState, WM_APP_DOWNLOAD, WM_APP_LAUNCH, WM_APP_STEAM_DL};

impl AppState {
    pub(super) fn sync_app_launch_hook(&mut self) {
        let want = self.model.settings.app_launch_animations && !self.demo_mode;
        if want && self.app_launch_hook.is_none() {
            self.app_launch_hook = AppLaunchHook::start(self.hwnd.0 as isize, WM_APP_LAUNCH);
        } else if !want && self.app_launch_hook.is_some() {
            self.app_launch_hook = None;
        }
    }

    pub(super) fn sync_download_monitor(&mut self) {
        let want = self.model.settings.mod_shelf && !self.demo_mode;
        if want && self.download_monitor.is_none() {
            self.download_monitor = DownloadMonitor::start(self.hwnd.0 as isize, WM_APP_DOWNLOAD);
        } else if !want && self.download_monitor.is_some() {
            self.download_monitor = None;
        }
        if !self.demo_mode && self.steam_dl_monitor.is_none() {
            self.steam_dl_monitor = SteamDownloadMonitor::start(self.hwnd.0 as isize, WM_APP_STEAM_DL);
        }
    }

    pub(super) fn on_steam_download_events(&mut self) {
        let events = match self.steam_dl_monitor.as_ref() {
            Some(mon) => mon.drain(),
            None => return,
        };
        for ev in events {
            match ev {
                SteamDownloadEvent::Active { name, progress_pct, staging } => {
                    if self.model.in_game_hidden {
                        continue;
                    }
                    let short: String = name.chars().take(12).collect();
                    let label = if staging {
                        format!("{short} · par.")
                    } else {
                        short
                    };
                    self.set_internal_live_activity(label, Some(progress_pct), 20);
                }
                SteamDownloadEvent::Cleared => {
                    self.clear_internal_live_activity();
                }
            }
        }
    }

    pub(super) fn on_app_launch_events(&mut self) {
        let specs = match self.app_launch_hook.as_ref() {
            Some(hook) => hook.drain(),
            None => return,
        };
        if !self.model.settings.app_launch_animations
            || self.model.in_game_hidden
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
            self.render_now(true);
            self.sync_anim_timer();
        }
    }

    pub(super) fn on_download_events(&mut self) {
        let events = match self.download_monitor.as_ref() {
            Some(mon) => mon.drain(),
            None => return,
        };
        for ev in events {
            match ev {
                DownloadEvent::Progress { file_name, bytes, total_bytes } => {
                    if self.model.in_game_hidden
                        || matches!(
                            self.model.state,
                            IslandState::Expanded | IslandState::QuickAsk | IslandState::GameBar
                        )
                    {
                        continue;
                    }
                    let now = std::time::Instant::now();
                    if self
                        .last_dl_progress_toast
                        .is_some_and(|t| now.duration_since(t) < std::time::Duration::from_millis(450))
                    {
                        continue;
                    }
                    self.last_dl_progress_toast = Some(now);
                    let pct = total_bytes
                        .filter(|&t| t > 0)
                        .map(|t| ((bytes.saturating_mul(100)) / t).min(99) as u8);
                    let short: String = file_name.chars().take(12).collect();
                    let title = if pct.is_some() {
                        short
                    } else {
                        let mb = bytes as f32 / (1024.0 * 1024.0);
                        format!("{short} {mb:.0}MB")
                    };
                    self.set_internal_live_activity(title, pct, 12);
                }
                DownloadEvent::Cleared => {
                    self.last_dl_progress_toast = None;
                    self.clear_internal_live_activity();
                }
                DownloadEvent::Completed(item) => {
                    self.last_dl_progress_toast = None;
                    self.clear_internal_live_activity();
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
        }
    }

    pub(super) fn sync_eco_mode_effects(&mut self) {
        if self.model.is_eco_mode() {
            self.model.aura_bass = 0.0;
            self.model.aura_mid = 0.0;
            self.model.aura_high = 0.0;
            self.model.media.audio_bars = [0.0; 5];
        }
        self.sync_media_visualizer_state();
        self.sync_media_timer();
        if !self.model.in_game_hidden {
            self.render_now(true);
            self.refresh_telemetry();
        }
        if self.settings_win.is_some() {
            let msg = if self.model.is_eco_mode() {
                "Modo Ahorro / Eco activo".into()
            } else {
                "Modo Ahorro / Eco desactivado".into()
            };
            self.push_settings_update(msg);
        }
    }

    pub(super) fn on_power_saver_broadcast(&mut self, enabled: bool) {
        self.power_monitor.set_battery_saver(enabled);
        if self.model.system_battery_saver != enabled {
            self.model.system_battery_saver = enabled;
            self.sync_eco_mode_effects();
        }
    }

    pub(super) fn on_power_broadcast(&mut self) {
        let alert = self.power_monitor.on_power_broadcast();
        let saver = self.power_monitor.is_battery_saver_active();
        if self.model.system_battery_saver != saver {
            self.model.system_battery_saver = saver;
            self.sync_eco_mode_effects();
        }
        let Some(alert) = alert else {
            return;
        };
        let (title, sub, col) = match alert {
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
            PowerAlert::PluggedIn(_) | PowerAlert::OnBattery(_) => return,
        };
        self.trigger_toast_kind(&title, &sub, 3.6, ToastKind::Power, col, None);
    }
}
