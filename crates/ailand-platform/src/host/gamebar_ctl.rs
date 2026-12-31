//! Integrated Game Bar (`IslandState::GameBar`): cached library scan, async WIC cover
//! decoding on a 256 KB thread, TV mode toggle, and re-hide on close during fullscreen games.

use ailand_core::{ColorRgba, GameBarTab, GameEntry, IslandState, MediaArtwork};
use ailand_gaming::{
    decode_game_cover_wic, find_playnite_exe, launch_game, launch_or_focus_playnite,
    scan_installed_games_cached, ForegroundKind, GamepadAction, HapticPattern,
};
use ailand_render::GameBarHit;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, PostMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE,
    HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE,
};

use crate::telemetry::local_time_hhmm;

use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST};

const VK_ESCAPE: usize = 0x1B;
const VK_RETURN: usize = 0x0D;
const VK_SPACE: usize = 0x20;
const VK_LEFT: usize = 0x25;
const VK_UP: usize = 0x26;
const VK_RIGHT: usize = 0x27;
const VK_DOWN: usize = 0x28;
const VK_TAB: usize = 0x09;
const VK_Q: usize = 0x51;
const VK_E: usize = 0x45;

impl AppState {
    pub(super) fn toggle_gamebar(&mut self, start_tab: GameBarTab) {
        if self.model.state == IslandState::GameBar {
            self.close_gamebar();
        } else {
            self.open_gamebar(start_tab);
        }
    }

    pub(super) fn open_gamebar(&mut self, start_tab: GameBarTab) {
        if self.model.in_game_hidden {
            self.model.in_game_hidden = false;
            unsafe { let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE); }
        }
        let tv_label = self
            .profiles
            .iter()
            .find(|p| p.id == self.model.settings.tv_profile_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        self.model.gamebar.mod_discord_enabled = self.model.settings.mod_discord;
        self.model.gamebar.active_tab = if start_tab == GameBarTab::Discord && !self.model.settings.mod_discord {
            GameBarTab::Utilities
        } else {
            start_tab
        };
        self.model.gamebar.tv_mode_active = self.tv_mode_active;
        self.model.gamebar.tv_profile_label = tv_label;
        self.model.gamebar.playnite_available =
            find_playnite_exe(&self.model.settings.playnite_path).is_some() || self.demo_games;
        self.model.gamebar.clock_text = local_time_hhmm().0;
        self.model.gamebar.status_text.clear();

        let games = if self.demo_games { synthetic_demo_games() } else { scan_installed_games_cached(12, false) };
        let cover_jobs: Vec<(usize, String, String)> = if self.demo_games { Vec::new() } else {
            games.iter().enumerate().filter(|(_, g)| !g.cover_path.is_empty())
                .map(|(i, g)| (i, g.appid.clone(), g.cover_path.clone())).collect()
        };
        let mid = if self.demo_games && games.len() >= 3 { 2 } else { 0 };
        self.model.gamebar.set_games(games);
        if mid > 0 { self.model.gamebar.selected_game = mid; self.model.gamebar.carousel_spring.snap(mid as f32); }
        if !cover_jobs.is_empty() {
            let (tx, hwnd_raw) = (self.async_tx.clone(), self.hwnd.0 as isize);
            let _ = std::thread::Builder::new().name("ailand-game-covers".into()).stack_size(256 * 1024).spawn(move || {
                let out: Vec<_> = cover_jobs.into_iter().filter_map(|(i, id, p)| {
                    decode_game_cover_wic(&p, 60_000 + i as u64).map(|(art, acc)| (id, art, acc))
                }).collect();
                if !out.is_empty() {
                    let _ = tx.send(AsyncToast::GameCoversReady(out));
                    unsafe { let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0)); }
                }
            });
        }

        self.gamebar_was_active = false;
        self.gamebar_ignore_deactivate_until = None;
        self.transition_to(IslandState::GameBar);
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE.0 as isize));
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
            );
        }
        super::quick_ask_ctl::force_foreground_hwnd(self.hwnd);
        if let Some(ref mut gp) = self.gamepad {
            gp.reset_nav_edges();
        }
        self.sync_discord_tab_visibility();
        self.sync_media_timer();
        self.sync_gp_combo_timer();
        self.set_gamebar_input_timer(true);
        self.haptic(HapticPattern::Open);
    }

    pub(super) fn on_exiting_gamebar(&mut self) {
        self.set_gamebar_input_timer(false);
        if let Some(ref svc) = self.discord_service {
            svc.send(ailand_gaming::DiscordCmd::SetTabVisible(false));
        }
        self.gamebar_was_active = false;
        self.gamebar_ignore_deactivate_until = None;
        self.model.release_gamebar_resources();
        self.render.clear_game_covers();
        self.render.trim_idle();
        crate::memory::compact_heaps();
        self.pending_post_lazy_trim = true;
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 as isize));
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        self.sync_gp_combo_timer();
        self.arm_idle_trim();
    }

    pub(super) fn close_gamebar(&mut self) {
        if self.model.state != IslandState::GameBar {
            return;
        }
        self.haptic(HapticPattern::Close);
        let back = self.idle_return_state();
        self.transition_to(back);
        self.sync_media_timer();
        // Re-hide island immediately if a fullscreen game is still running and hiding is enabled.
        let in_game = self
            .game_tracker
            .as_ref()
            .is_some_and(|gt| matches!(gt.current_state(), ForegroundKind::Game(_)));
        if in_game && self.model.settings.game_mode_hide_island {
            self.hide_island_for_game();
        }
    }

    pub(super) fn handle_gamebar_hit(&mut self, hit: GameBarHit) {
        match hit {
            GameBarHit::Close => self.close_gamebar(),
            GameBarHit::Tab(t) => {
                if self.model.gamebar.active_tab != t {
                    self.model.gamebar.active_tab = t;
                    self.model.gamebar.pulse_focus();
                    self.haptic(HapticPattern::Tab);
                    self.sync_discord_tab_visibility();
                    self.sync_anim_timer();
                    self.render_now(false);
                }
            }
            GameBarHit::ToggleTvMode => {
                self.model.gamebar.utility_focus = 0;
                self.trigger_gamebar_confirm();
            }
            GameBarHit::LaunchPlaynite => {
                self.model.gamebar.utility_focus = 1;
                self.trigger_gamebar_confirm();
            }
            GameBarHit::GameCard(idx) => {
                if idx == self.model.gamebar.selected_game {
                    self.trigger_gamebar_confirm();
                } else {
                    self.model.gamebar.select_game(idx);
                    self.haptic(HapticPattern::Nav);
                    self.sync_anim_timer();
                    self.render_now(false);
                }
            }
            GameBarHit::DiscordJoinLeave
            | GameBarHit::DiscordMute
            | GameBarHit::DiscordDeaf
            | GameBarHit::DiscordCloseApp => {
                self.model.gamebar.discord_focus = match hit {
                    GameBarHit::DiscordJoinLeave => 0,
                    GameBarHit::DiscordMute => 1,
                    GameBarHit::DiscordDeaf => 2,
                    _ => 3,
                };
                self.haptic(HapticPattern::Toggle);
                self.handle_discord_gamebar_action(hit);
            }
        }
    }

    pub(super) fn on_gamebar_key_down(&mut self, vk: usize) {
        match vk {
            VK_ESCAPE => self.close_gamebar(),
            VK_TAB | VK_E => {
                self.model.gamebar.step_tab(1);
                self.haptic(HapticPattern::Tab);
                self.sync_discord_tab_visibility();
                self.sync_anim_timer();
                self.render_now(false);
            }
            VK_Q => {
                self.model.gamebar.step_tab(-1);
                self.haptic(HapticPattern::Tab);
                self.sync_discord_tab_visibility();
                self.sync_anim_timer();
                self.render_now(false);
            }
            VK_LEFT | VK_UP => {
                self.model.gamebar.move_focus(-1);
                self.haptic(HapticPattern::Nav);
                self.sync_anim_timer();
                self.render_now(false);
            }
            VK_RIGHT | VK_DOWN => {
                self.model.gamebar.move_focus(1);
                self.haptic(HapticPattern::Nav);
                self.sync_anim_timer();
                self.render_now(false);
            }
            VK_RETURN | VK_SPACE => self.trigger_gamebar_confirm(),
            _ => {}
        }
    }

    pub(super) fn on_gamebar_input_tick(&mut self) {
        if self.model.state != IslandState::GameBar {
            self.set_gamebar_input_timer(false);
            return;
        }
        let actions = if let Some(ref mut gp) = self.gamepad {
            gp.poll_navigation()
        } else {
            return;
        };
        let mut dirty = false;
        for act in actions {
            match act {
                GamepadAction::TabPrev => { self.model.gamebar.step_tab(-1); self.sync_discord_tab_visibility(); self.haptic(HapticPattern::Tab); dirty = true; }
                GamepadAction::TabNext => { self.model.gamebar.step_tab(1); self.sync_discord_tab_visibility(); self.haptic(HapticPattern::Tab); dirty = true; }
                GamepadAction::NavLeft | GamepadAction::NavUp => { self.model.gamebar.move_focus(-1); self.haptic(HapticPattern::Nav); dirty = true; }
                GamepadAction::NavRight | GamepadAction::NavDown => { self.model.gamebar.move_focus(1); self.haptic(HapticPattern::Nav); dirty = true; }
                GamepadAction::Scrub(dx) => { self.model.gamebar.scrub_carousel(dx); dirty = true; }
                GamepadAction::Confirm => { self.trigger_gamebar_confirm(); return; }
                GamepadAction::Back | GamepadAction::ToggleGameBar => { self.close_gamebar(); return; }
            }
        }
        if dirty {
            self.sync_anim_timer();
            self.render_now(false);
        }
    }

    pub(super) fn trigger_gamebar_confirm(&mut self) {
        match self.model.gamebar.active_tab {
            GameBarTab::Utilities => {
                if self.model.gamebar.utility_focus == 0 {
                    self.haptic(HapticPattern::Toggle);
                    self.toggle_tv_mode();
                } else {
                    self.haptic(HapticPattern::Confirm);
                    let (ok, msg) = launch_or_focus_playnite(&self.model.settings.playnite_path);
                    self.model.gamebar.status_text = msg.clone();
                    if ok {
                        self.close_gamebar();
                        self.trigger_toast("Playnite", &msg, 2.2);
                    } else {
                        self.render_now(false);
                    }
                }
            }
            GameBarTab::Games => {
                if let Some(g) = self.model.gamebar.games.get(self.model.gamebar.selected_game).cloned() {
                    self.haptic(HapticPattern::Confirm);
                    if launch_game(&g) {
                        self.close_gamebar();
                        self.trigger_toast("Iniciando", &g.title, 2.4);
                    }
                }
            }
            GameBarTab::Discord => {
                self.haptic(HapticPattern::Toggle);
                let hit = match self.model.gamebar.discord_focus {
                    0 => GameBarHit::DiscordJoinLeave,
                    1 => GameBarHit::DiscordMute,
                    2 => GameBarHit::DiscordDeaf,
                    _ => GameBarHit::DiscordCloseApp,
                };
                self.handle_discord_gamebar_action(hit);
            }
        }
    }

    pub(super) fn toggle_tv_mode(&mut self) {
        if self.demo_games {
            self.tv_mode_active = !self.tv_mode_active;
            self.model.gamebar.tv_mode_active = self.tv_mode_active;
            self.model.gamebar.status_text = if self.tv_mode_active {
                "Modo TV activo (demo)".into()
            } else {
                "Escritorio activo (demo)".into()
            };
            self.render_now(false);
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
            self.model.gamebar.status_text = msg.into();
            self.render_now(false);
            return;
        };
        let next_tv = !self.tv_mode_active;
        self.model.gamebar.status_text = format!("Aplicando «{}»...", prof.name);
        self.render_now(false);
        self.spawn_apply_profile(prof, Some(next_tv));
    }
}

fn synthetic_demo_games() -> Vec<GameEntry> {
    let palettes: &[(&str, u32, ColorRgba, ColorRgba)] = &[
        ("Elden Ring", 14200, ColorRgba::from_hex(0xD9A441, 1.0), ColorRgba::from_hex(0x1E1912, 1.0)),
        ("Cyberpunk 2077", 8640, ColorRgba::from_hex(0xF5D033, 1.0), ColorRgba::from_hex(0x182531, 1.0)),
        ("Hades II", 4120, ColorRgba::from_hex(0x34D399, 1.0), ColorRgba::from_hex(0x0E1F1D, 1.0)),
        ("Baldur's Gate 3", 11850, ColorRgba::from_hex(0xDC2626, 1.0), ColorRgba::from_hex(0x1B1218, 1.0)),
        ("Silksong", 2400, ColorRgba::from_hex(0xEC4899, 1.0), ColorRgba::from_hex(0x1D1119, 1.0)),
    ];
    palettes
        .iter()
        .enumerate()
        .map(|(i, (title, pt, acc, bg))| {
            let (w, h) = (124u32, 172u32);
            let mut pbgra = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                let t = y as f32 / h as f32;
                for x in 0..w {
                    let s = x as f32 / w as f32;
                    let r = ((bg.r * (1.0 - t) + acc.r * t * (0.45 + 0.55 * s)).clamp(0.0, 1.0) * 255.0) as u8;
                    let g = ((bg.g * (1.0 - t) + acc.g * t * (0.45 + 0.55 * s)).clamp(0.0, 1.0) * 255.0) as u8;
                    let b = ((bg.b * (1.0 - t) + acc.b * t * (0.45 + 0.55 * s)).clamp(0.0, 1.0) * 255.0) as u8;
                    let idx = ((y * w + x) * 4) as usize;
                    pbgra[idx] = b;
                    pbgra[idx + 1] = g;
                    pbgra[idx + 2] = r;
                    pbgra[idx + 3] = 255;
                }
            }
            GameEntry {
                appid: format!("demo_{i}"),
                title: (*title).to_string(),
                playtime_minutes: *pt,
                last_played: 1_700_000_000 - i as i64 * 1000,
                cover_path: String::new(),
                launch_uri: String::new(),
                store: if i % 2 == 0 { "steam" } else { "epic" }.into(),
                cover: Some(MediaArtwork { id: 50_000 + i as u64, width: w, height: h, pbgra }),
                accent: Some(*acc),
            }
        })
        .collect()
}
