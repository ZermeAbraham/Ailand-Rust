//! Gaming monitors (`GameTracker`, XInput hotplug), lazy 2-tab Game Bar,
//! TV mode toggle, and background Display/HDR workers.

use std::sync::mpsc;

use ailand_core::{DisplayAudioProfile, GameBarTab};
use ailand_gaming::{apply_profile, toggle_monitor_hdr, GameTracker, GamepadInput};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE};

use crate::gamebar_win::{GameBarEvent, GameBarWindow};

use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST, WM_APP_GAMEBAR, WM_APP_GAME_STATE};

impl AppState {
    pub(super) fn start_gaming_monitors(&mut self) {
        if self.game_tracker.is_none() && self.model.settings.mod_gaming {
            self.game_tracker = GameTracker::start(self.hwnd.0 as isize, WM_APP_GAME_STATE);
        }
        self.refresh_gamepad_presence();
    }

    pub(super) fn stop_gaming_monitors(&mut self) {
        self.game_tracker = None;
        self.set_gp_combo_timer(false);
        self.gamepad = None;
    }

    pub(super) fn refresh_gamepad_presence(&mut self) {
        if !self.model.settings.mod_gaming {
            self.set_gp_combo_timer(false);
            self.gamepad = None;
            return;
        }
        if self.gamepad.is_none() {
            self.gamepad = GamepadInput::try_load();
        }
        let connected = self
            .gamepad
            .as_ref()
            .is_some_and(GamepadInput::has_any_connected);
        self.set_gp_combo_timer(connected);
    }

    pub(super) fn on_game_state_changed(&mut self) {
        if !self.model.settings.game_mode_hide_island {
            if self.model.in_game_hidden {
                self.restore_island_from_game();
            }
            return;
        }
        let active_game = self.game_tracker.as_ref().and_then(GameTracker::current_game);
        if active_game.is_some() && !self.model.in_game_hidden {
            self.model.in_game_hidden = true;
            self.cancel_hover_timers();
            self.sync_anim_timer();
            self.sync_media_timer();
            self.sync_oled_timer();
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.trim_idle_resources();
        } else if active_game.is_none() && self.model.in_game_hidden {
            self.restore_island_from_game();
        }
    }

    pub(super) fn restore_island_from_game(&mut self) {
        self.model.in_game_hidden = false;
        self.sync_oled_timer();
        self.sync_media_timer();
        self.sync_anim_timer();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        let _ = self.render.render(&self.model, true);
    }

    pub(super) fn on_gamepad_combo_tick(&mut self) {
        if self.gamebar_win.is_none() {
            let triggered = self
                .gamepad
                .as_mut()
                .is_some_and(GamepadInput::poll_combo);
            if triggered {
                self.toggle_gamebar(GameBarTab::Utilities);
            }
        }
    }

    pub(super) fn toggle_gamebar(&mut self, start_tab: GameBarTab) {
        if let Some(gb) = self.gamebar_win.take() {
            gb.close();
            self.gamebar_rx = None;
            return;
        }
        let tv_label = self
            .profiles
            .iter()
            .find(|p| p.id == self.model.settings.tv_profile_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let game_name = self
            .game_tracker
            .as_ref()
            .and_then(GameTracker::current_game)
            .unwrap_or_default();
        let (tx, rx) = mpsc::channel();
        if let Ok(gb) = GameBarWindow::open(
            self.hwnd,
            WM_APP_GAMEBAR,
            tx,
            self.screen,
            self.dpi,
            self.scale,
            self.backend,
            self.model.theme,
            start_tab,
            self.tv_mode_active,
            tv_label,
            game_name,
            self.model.settings.playnite_path.clone(),
            self.model.settings.gamepad_haptics,
            self.demo_games,
        ) {
            self.gamebar_win = Some(gb);
            self.gamebar_rx = Some(rx);
        }
    }

    pub(super) fn on_gamebar_events(&mut self) {
        let events: Vec<GameBarEvent> = match self.gamebar_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        for ev in events {
            match ev {
                GameBarEvent::Closed => {
                    self.gamebar_win = None;
                    self.gamebar_rx = None;
                    self.trim_idle_resources();
                }
                GameBarEvent::ToggleTvMode => self.toggle_tv_mode(),
                GameBarEvent::StatusToast(title, body) => {
                    self.trigger_toast(&title, &body, 2.2);
                }
            }
        }
    }

    pub(super) fn toggle_tv_mode(&mut self) {
        if self.demo_games {
            self.tv_mode_active = !self.tv_mode_active;
            let msg = if self.tv_mode_active {
                "Modo TV activo (demo)"
            } else {
                "Escritorio activo (demo)"
            };
            if let Some(ref gb) = self.gamebar_win {
                gb.set_tv_mode(self.tv_mode_active, msg.into());
            }
            return;
        }
        let target_id = if self.tv_mode_active {
            &self.model.settings.desktop_profile_id
        } else {
            &self.model.settings.tv_profile_id
        };
        let profile = self
            .profiles
            .iter()
            .find(|p| !target_id.is_empty() && p.id == *target_id)
            .cloned()
            .or_else(|| {
                if self.tv_mode_active {
                    self.profiles.first().cloned()
                } else {
                    self.profiles
                        .iter()
                        .find(|p| {
                            let low = p.name.to_ascii_lowercase();
                            low.contains("tv") || low.contains("tele") || low.contains("sala")
                        })
                        .cloned()
                }
            });
        let Some(prof) = profile else {
            let msg = "Configura perfiles TV/Escritorio en Configuración";
            if let Some(ref gb) = self.gamebar_win {
                gb.set_tv_mode(self.tv_mode_active, msg.into());
            }
            self.trigger_toast("Modo TV", msg, 2.6);
            return;
        };
        let next_tv = !self.tv_mode_active;
        self.spawn_apply_profile(prof, Some(next_tv));
    }

    pub(super) fn spawn_apply_profile(
        &self,
        profile: DisplayAudioProfile,
        next_tv: Option<bool>,
    ) {
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let (ok, msg) = apply_profile(&profile);
            let _ = tx.send(AsyncToast::Show {
                title: if ok {
                    "Pantalla".into()
                } else {
                    "Error pantalla".into()
                },
                body: msg,
                tv_state: ok.then_some(next_tv).flatten(),
            });
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    WM_APP_ASYNC_TOAST,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    pub(super) fn spawn_hdr_toggle(&self) {
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let (ok, msg) = toggle_monitor_hdr(None);
            let _ = tx.send(AsyncToast::Show {
                title: if ok {
                    "HDR".into()
                } else {
                    "HDR no disponible".into()
                },
                body: msg,
                tv_state: None,
            });
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    WM_APP_ASYNC_TOAST,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }
}
