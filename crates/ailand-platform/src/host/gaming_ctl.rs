//! Gaming monitors (`GameTracker`, XInput + Sony HID hotplug), INTEGRATED Game Bar
//! (`IslandState::GameBar` inside the main island — 0 extra RenderEngine!), TV mode,
//! calibrated monotonic haptics, and background Display/HDR workers.

use ailand_core::{
    ColorRgba, DisplayAudioProfile, GameBarTab, GameEntry, IslandState, MediaArtwork, ToastKind,
};
use ailand_gaming::{
    apply_profile, decode_game_cover_wic, find_playnite_exe, launch_game,
    launch_or_focus_playnite, scan_installed_games, toggle_monitor_hdr, ControllerEvent,
    ForegroundKind, GameTracker, GamepadAction, GamepadInput, HapticPattern,
};
use crate::services::{
    raw_input_is_consumer_home, register_gamepad_raw_input, unregister_gamepad_raw_input,
};
use std::time::{Duration, Instant};
use ailand_render::GameBarHit;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, PostMessageW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow,
    GWL_EXSTYLE, SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE,
};

use crate::telemetry::local_time_hhmm;

use super::{AppState, AsyncToast, WM_APP_ASYNC_TOAST, WM_APP_GAME_STATE};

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
    pub(super) fn start_gaming_monitors(&mut self) {
        if self.game_tracker.is_none()
            && (self.model.settings.mod_gaming || self.model.settings.smart_browser_peek)
        {
            self.game_tracker = GameTracker::start(self.hwnd.0 as isize, WM_APP_GAME_STATE);
        }
        if self.model.settings.mod_gaming && !self.raw_input_registered {
            register_gamepad_raw_input(self.hwnd);
            self.raw_input_registered = true;
        }
        self.refresh_gamepad_presence();
        self.gamepad_initialized = true;
        self.on_game_state_changed();
    }

    pub(super) fn stop_gaming_monitors(&mut self) {
        self.game_tracker = None;
        self.cancel_fg_debounce();
        if self.raw_input_registered {
            unregister_gamepad_raw_input();
            self.raw_input_registered = false;
        }
        self.set_gp_combo_timer(false);
        self.set_gamebar_input_timer(false);
        if let Some(ref gp) = self.gamepad {
            gp.stop_rumble();
        }
        self.gamepad = None;
        self.gamepad_initialized = false;
    }

    pub(super) fn on_raw_input(&mut self, lparam: LPARAM) {
        if !self.model.settings.mod_gaming || !raw_input_is_consumer_home(lparam) {
            return;
        }
        let now = Instant::now();
        let cooled = self
            .last_raw_home
            .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(350));
        if cooled {
            self.last_raw_home = Some(now);
            self.toggle_gamebar(GameBarTab::Utilities);
        }
    }

    pub(super) fn refresh_gamepad_presence(&mut self) {
        if !self.model.settings.mod_gaming {
            self.set_gp_combo_timer(false);
            self.gamepad = None;
            return;
        }
        let events = if let Some(ref mut gp) = self.gamepad {
            gp.rescan_and_diff()
        } else {
            self.gamepad = GamepadInput::try_load();
            Vec::new()
        };
        let connected = self
            .gamepad
            .as_ref()
            .is_some_and(GamepadInput::has_any_connected);
        self.set_gp_combo_timer(connected);

        if self.gamepad_initialized
            && !self.model.in_game_hidden
            && !matches!(self.model.state, IslandState::GameBar | IslandState::QuickAsk)
        {
            for ev in events {
                match ev {
                    ControllerEvent::Connected(snap) => {
                        let sub = match snap.battery_percent {
                            Some(p) if snap.battery_charging => {
                                format!("{} · Cargando {p}%", snap.transport)
                            }
                            Some(p) => format!("{} · Batería {p}%", snap.transport),
                            None => snap.transport.to_string(),
                        };
                        self.trigger_toast_kind(
                            &format!("{} conectado", snap.name),
                            &sub,
                            3.0,
                            ToastKind::Gamepad,
                            None,
                            None,
                        );
                    }
                    ControllerEvent::Disconnected(name) => {
                        self.trigger_toast_kind(
                            &format!("{name} desconectado"),
                            "Mando desconectado",
                            2.4,
                            ToastKind::Gamepad,
                            None,
                            None,
                        );
                    }
                }
            }
        }
    }

    pub(super) fn gamepad_summary(&self) -> String {
        self.gamepad
            .as_ref()
            .map(GamepadInput::connected_summary)
            .unwrap_or_else(|| String::from("Módulo desactivado"))
    }

    pub(super) fn haptic(&self, pattern: HapticPattern) {
        if self.model.settings.gamepad_haptics {
            if let Some(ref gp) = self.gamepad {
                gp.trigger_haptic(pattern);
            }
        }
    }

    pub(super) fn on_game_state_changed(&mut self) {
        let kind = self
            .game_tracker
            .as_ref()
            .map(GameTracker::current_state)
            .unwrap_or(ForegroundKind::Normal);

        if let ForegroundKind::Game(name) = kind {
            self.cancel_fg_debounce();
            let discord_hit = self.model.settings.mod_discord
                && ailand_gaming::matches_discord_trigger_game(
                    &name,
                    &self.model.settings.discord_trigger_games,
                )
                && self.model.gamebar.game_name != name;
            self.model.gamebar.game_name = name.clone();
            self.model.smart_peek_active = false;
            if discord_hit {
                self.trigger_toast(
                    &format!("Discord · {name}"),
                    "Pulsa Ctrl+Alt+D para voz o abrir canal",
                    4.0,
                );
            }
            if self.model.settings.game_mode_hide_island && self.model.state != IslandState::GameBar {
                if !self.model.in_game_hidden {
                    self.model.in_game_hidden = true;
                    self.cancel_hover_timers();
                    self.sync_anim_timer();
                    self.sync_media_visualizer_state();
                    self.sync_media_timer();
                    self.sync_oled_timer();
                    self.suspend_otp_services(true);
                    unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); }
                    self.trim_idle_resources();
                }
            } else if self.model.in_game_hidden {
                self.restore_island_from_game();
            }
            return;
        }

        // Debounce TopEdgePeek <-> Normal transitions to prevent Chrome tooltip/popup jitter.
        self.pending_fg_kind = Some(kind);
        self.arm_fg_debounce();
    }

    pub(super) fn apply_pending_foreground_kind(&mut self) {
        let Some(kind) = self.pending_fg_kind.take() else {
            return;
        };
        if matches!(
            self.model.state,
            IslandState::Expanded | IslandState::QuickAsk | IslandState::GameBar
        ) {
            return;
        }
        match kind {
            ForegroundKind::Game(_) => {}
            ForegroundKind::TopEdgePeek => {
                self.model.gamebar.game_name.clear();
                if self.model.in_game_hidden {
                    self.restore_island_from_game();
                }
                let want_peek = self.model.settings.smart_browser_peek;
                if self.model.smart_peek_active != want_peek {
                    self.model.smart_peek_active = want_peek;
                    if want_peek && self.model.state == IslandState::Compact && !self.model.hovered {
                        self.transition_to(IslandState::Peek);
                    }
                }
            }
            ForegroundKind::Normal => {
                self.model.gamebar.game_name.clear();
                if self.model.in_game_hidden {
                    self.restore_island_from_game();
                }
                if self.model.smart_peek_active {
                    self.model.smart_peek_active = false;
                    if !self.model.manual_peek && self.model.state == IslandState::Peek && !self.model.hovered {
                        self.transition_to(IslandState::Compact);
                    }
                }
            }
        }
    }

    pub(super) fn restore_island_from_game(&mut self) {
        self.model.in_game_hidden = false;
        self.sync_oled_timer();
        self.sync_media_visualizer_state();
        self.sync_media_timer();
        self.sync_anim_timer();
        self.suspend_otp_services(false);
        unsafe { let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE); }
        let _ = self.render.render(&self.model, true);
    }

    pub(super) fn trigger_discord_voice_action(&mut self) {
        if !self.model.settings.mod_discord {
            self.trigger_toast(
                "Discord",
                "Activa Discord Local RPC en Configuración → Integraciones",
                2.8,
            );
            return;
        }
        let cid = self.model.settings.discord_client_id.trim();
        let url = self.model.settings.discord_channel_url.trim();
        if !cid.is_empty() && ailand_gaming::is_discord_ipc_available() {
            if let Ok(mut client) = ailand_gaming::DiscordIpcClient::connect(cid) {
                if let Ok((mute, _deaf)) = client.get_voice_mute_deaf() {
                    let next = !mute;
                    if client.set_voice_mute(next).is_ok() {
                        self.trigger_toast(
                            "Discord Voz",
                            if next { "Micrófono silenciado" } else { "Micrófono activado" },
                            2.2,
                        );
                        return;
                    }
                }
            }
        }
        if !url.is_empty() && ailand_gaming::open_discord_channel_url(url) {
            self.trigger_toast("Discord", "Abriendo canal configurado…", 2.2);
            return;
        }
        self.trigger_toast(
            "Discord",
            "Configura Client ID o enlace de canal en Integraciones",
            2.8,
        );
    }

    pub(super) fn on_gamepad_combo_tick(&mut self) {
        if self.model.state != IslandState::GameBar {
            let triggered = self
                .gamepad
                .as_mut()
                .is_some_and(GamepadInput::poll_combo);
            if triggered {
                self.open_gamebar(GameBarTab::Utilities);
            }
        }
    }

    // ── Integrated Game Bar (`IslandState::GameBar`) ────────────────────────

    pub(super) fn toggle_gamebar(&mut self, start_tab: GameBarTab) {
        if self.model.state == IslandState::GameBar {
            self.close_gamebar();
        } else {
            self.open_gamebar(start_tab);
        }
    }

    pub(super) fn open_gamebar(&mut self, start_tab: GameBarTab) {
        let was_hidden = self.model.in_game_hidden;
        if was_hidden {
            self.model.in_game_hidden = false;
            unsafe { let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE); }
        }
        let tv_label = self
            .profiles
            .iter()
            .find(|p| p.id == self.model.settings.tv_profile_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        self.model.gamebar.active_tab = start_tab;
        self.model.gamebar.tv_mode_active = self.tv_mode_active;
        self.model.gamebar.tv_profile_label = tv_label;
        self.model.gamebar.playnite_available =
            find_playnite_exe(&self.model.settings.playnite_path).is_some() || self.demo_games;
        self.model.gamebar.clock_text = local_time_hhmm().0;
        self.model.gamebar.status_text.clear();

        let mut games = if self.demo_games {
            synthetic_demo_games()
        } else {
            scan_installed_games(12)
        };
        if !self.demo_games {
            for (i, g) in games.iter_mut().enumerate() {
                if let Some((art, acc)) = decode_game_cover_wic(&g.cover_path, 60_000 + i as u64) {
                    g.cover = Some(art);
                    g.accent = acc;
                }
            }
        }
        let mid = if self.demo_games && games.len() >= 3 { 2 } else { 0 };
        self.model.gamebar.set_games(games);
        if mid > 0 {
            self.model.gamebar.selected_game = mid;
            self.model.gamebar.carousel_spring.snap(mid as f32);
        }

        // Temporarily allow keyboard focus on the island HWND while Game Bar is open.
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE.0 as isize));
            let _ = SetForegroundWindow(self.hwnd);
        }
        if let Some(ref mut gp) = self.gamepad {
            gp.reset_nav_edges();
        }
        self.transition_to(IslandState::GameBar);
        self.sync_media_timer();
        self.set_gamebar_input_timer(true);
        self.haptic(HapticPattern::Open);
    }

    pub(super) fn on_exiting_gamebar(&mut self) {
        self.set_gamebar_input_timer(false);
        self.model.release_gamebar_resources();
        self.render.clear_game_covers();
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 as isize));
        }
        self.trim_idle_resources();
    }

    pub(super) fn close_gamebar(&mut self) {
        if self.model.state != IslandState::GameBar {
            return;
        }
        self.haptic(HapticPattern::Close);
        let back = self.idle_return_state();
        self.transition_to(back);
        self.sync_media_timer();
    }

    pub(super) fn handle_gamebar_hit(&mut self, hit: GameBarHit) {
        match hit {
            GameBarHit::Close => self.close_gamebar(),
            GameBarHit::Tab(t) => {
                if self.model.gamebar.active_tab != t {
                    self.model.gamebar.active_tab = t;
                    self.model.gamebar.pulse_focus();
                    self.haptic(HapticPattern::Tab);
                    self.sync_anim_timer();
                    let _ = self.render.render(&self.model, false);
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
                    let _ = self.render.render(&self.model, false);
                }
            }
        }
    }

    pub(super) fn on_gamebar_key_down(&mut self, vk: usize) {
        match vk {
            VK_ESCAPE => self.close_gamebar(),
            VK_TAB | VK_E => {
                self.model.gamebar.step_tab(1);
                self.haptic(HapticPattern::Tab);
                self.sync_anim_timer();
                let _ = self.render.render(&self.model, false);
            }
            VK_Q => {
                self.model.gamebar.step_tab(-1);
                self.haptic(HapticPattern::Tab);
                self.sync_anim_timer();
                let _ = self.render.render(&self.model, false);
            }
            VK_LEFT | VK_UP => {
                self.model.gamebar.move_focus(-1);
                self.haptic(HapticPattern::Nav);
                self.sync_anim_timer();
                let _ = self.render.render(&self.model, false);
            }
            VK_RIGHT | VK_DOWN => {
                self.model.gamebar.move_focus(1);
                self.haptic(HapticPattern::Nav);
                self.sync_anim_timer();
                let _ = self.render.render(&self.model, false);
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
                GamepadAction::TabPrev => {
                    self.model.gamebar.step_tab(-1);
                    self.haptic(HapticPattern::Tab);
                    dirty = true;
                }
                GamepadAction::TabNext => {
                    self.model.gamebar.step_tab(1);
                    self.haptic(HapticPattern::Tab);
                    dirty = true;
                }
                GamepadAction::NavLeft | GamepadAction::NavUp => {
                    self.model.gamebar.move_focus(-1);
                    self.haptic(HapticPattern::Nav);
                    dirty = true;
                }
                GamepadAction::NavRight | GamepadAction::NavDown => {
                    self.model.gamebar.move_focus(1);
                    self.haptic(HapticPattern::Nav);
                    dirty = true;
                }
                GamepadAction::Scrub(dx) => {
                    self.model.gamebar.scrub_carousel(dx);
                    dirty = true;
                }
                GamepadAction::Confirm => {
                    self.trigger_gamebar_confirm();
                    return;
                }
                GamepadAction::Back | GamepadAction::ToggleGameBar => {
                    self.close_gamebar();
                    return;
                }
            }
        }
        if dirty {
            self.sync_anim_timer();
            let _ = self.render.render(&self.model, false);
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
                        let _ = self.render.render(&self.model, false);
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
            let _ = self.render.render(&self.model, false);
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
            let _ = self.render.render(&self.model, false);
            return;
        };
        let next_tv = !self.tv_mode_active;
        self.model.gamebar.status_text = format!("Aplicando «{}»...", prof.name);
        let _ = self.render.render(&self.model, false);
        self.spawn_apply_profile(prof, Some(next_tv));
    }

    pub(super) fn spawn_apply_profile(&self, profile: DisplayAudioProfile, next_tv: Option<bool>) {
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let (ok, msg) = apply_profile(&profile);
            let _ = tx.send(AsyncToast::Show {
                title: if ok { "Pantalla".into() } else { "Error pantalla".into() },
                body: msg,
                tv_state: ok.then_some(next_tv).flatten(),
            });
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0));
            }
        });
    }

    pub(super) fn spawn_hdr_toggle(&self) {
        let tx = self.async_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let (ok, msg) = toggle_monitor_hdr(None);
            let _ = tx.send(AsyncToast::Show {
                title: if ok { "HDR".into() } else { "HDR no disponible".into() },
                body: msg,
                tv_state: None,
            });
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), WM_APP_ASYNC_TOAST, WPARAM(0), LPARAM(0));
            }
        });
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
                cover: Some(MediaArtwork {
                    id: 50_000 + i as u64,
                    width: w,
                    height: h,
                    pbgra,
                }),
                accent: Some(*acc),
            }
        })
        .collect()
}
