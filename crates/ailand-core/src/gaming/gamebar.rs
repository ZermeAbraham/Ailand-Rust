//! Game entry model and lightweight 2-Tab Game Bar state machine (+ optional Discord tab).

use crate::media::MediaArtwork;
use crate::motion::{Spring1D, SpringParams};
use crate::theme::ColorRgba;

pub const GAMEBAR_W: f32 = 660.0;
pub const GAMEBAR_H: f32 = 296.0;
pub const GAMEBAR_RADIUS: f32 = 24.0;

pub const SETTINGS_WIN_W: f32 = 680.0;
pub const SETTINGS_WIN_H: f32 = 480.0;
pub const SETTINGS_WIN_RADIUS: f32 = 20.0;

pub const SPRING_CAROUSEL: SpringParams = SpringParams {
    stiffness: 210.0,
    damping: 22.0,
};

pub const SPRING_FOCUS_POP: SpringParams = SpringParams {
    stiffness: 340.0,
    damping: 24.0,
};

#[derive(Debug, Clone, PartialEq)]
pub struct GameEntry {
    pub appid: String,
    pub title: String,
    pub playtime_minutes: u32,
    pub last_played: i64,
    pub cover_path: String,
    pub launch_uri: String,
    pub store: String,
    pub cover: Option<MediaArtwork>,
    pub accent: Option<ColorRgba>,
}

impl GameEntry {
    pub fn playtime_label(&self) -> String {
        let hrs = self.playtime_minutes as f32 / 60.0;
        if hrs >= 10.0 {
            format!("{hrs:.0} h")
        } else if hrs >= 1.0 {
            format!("{hrs:.1} h")
        } else if self.playtime_minutes > 0 {
            format!("{} min", self.playtime_minutes)
        } else if self.store.eq_ignore_ascii_case("epic") {
            String::from("Epic Games")
        } else if self.last_played > 0 {
            String::from("Reciente")
        } else {
            String::from("Instalado")
        }
    }
}

/// Strictly 2 tabs (`Utilidades`, `Juegos`) by default, plus optional `Discord` when enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GameBarTab {
    #[default]
    Utilities,
    Games,
    Discord,
}

impl GameBarTab {
    pub const BASE: [GameBarTab; 2] = [GameBarTab::Utilities, GameBarTab::Games];
    pub const WITH_DISCORD: [GameBarTab; 3] = [
        GameBarTab::Utilities,
        GameBarTab::Games,
        GameBarTab::Discord,
    ];

    pub const fn visible_tabs(mod_discord: bool) -> &'static [GameBarTab] {
        if mod_discord {
            &Self::WITH_DISCORD
        } else {
            &Self::BASE
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            GameBarTab::Utilities => "Utilidades",
            GameBarTab::Games => "Juegos",
            GameBarTab::Discord => "Discord",
        }
    }
}

/// Hovered interactive card inside `IslandState::GameBar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GameBarHover {
    #[default]
    None,
    Utility(usize),
    Game(usize),
    Discord(usize),
}

#[derive(Debug, Clone)]
pub struct GameBarModel {
    pub active_tab: GameBarTab,
    pub mod_discord_enabled: bool,
    pub utility_focus: usize,
    pub discord_focus: usize,
    pub tv_mode_active: bool,
    pub tv_profile_label: String,
    pub playnite_available: bool,
    pub status_text: String,
    pub game_name: String,
    pub clock_text: String,
    pub games: Vec<GameEntry>,
    pub selected_game: usize,
    pub carousel_spring: Spring1D,
    pub focus_pop_spring: Spring1D,
    pub hover_close: bool,
    pub hover_tab: Option<GameBarTab>,
    pub hover_item: GameBarHover,
}

impl Default for GameBarModel {
    fn default() -> Self {
        Self::new()
    }
}

impl GameBarModel {
    pub fn new() -> Self {
        Self {
            active_tab: GameBarTab::Utilities,
            mod_discord_enabled: false,
            utility_focus: 0,
            discord_focus: 0,
            tv_mode_active: false,
            tv_profile_label: String::from("Perfil TV"),
            playnite_available: false,
            status_text: String::new(),
            game_name: String::new(),
            clock_text: String::from("00:00"),
            games: Vec::new(),
            selected_game: 0,
            carousel_spring: Spring1D::new(0.0),
            focus_pop_spring: Spring1D::new(1.0),
            hover_close: false,
            hover_tab: None,
            hover_item: GameBarHover::None,
        }
    }

    pub fn set_games(&mut self, games: Vec<GameEntry>) {
        self.games = games;
        if self.selected_game >= self.games.len() {
            self.selected_game = 0;
        }
        self.carousel_spring.snap(self.selected_game as f32);
    }

    pub fn step_tab(&mut self, delta: i32) {
        let tabs = GameBarTab::visible_tabs(self.mod_discord_enabled);
        let cur = tabs.iter().position(|&t| t == self.active_tab).unwrap_or(0) as i32;
        let next = (cur + delta).rem_euclid(tabs.len() as i32) as usize;
        self.active_tab = tabs[next];
        self.hover_item = GameBarHover::None;
        self.pulse_focus();
    }

    pub fn move_focus(&mut self, delta: i32) {
        match self.active_tab {
            GameBarTab::Utilities => {
                let next = (self.utility_focus as i32 + delta).rem_euclid(2) as usize;
                if next != self.utility_focus {
                    self.utility_focus = next;
                    self.pulse_focus();
                }
            }
            GameBarTab::Games => {
                if self.games.is_empty() {
                    return;
                }
                let len = self.games.len() as i32;
                let next = (self.selected_game as i32 + delta).clamp(0, len - 1) as usize;
                if next != self.selected_game {
                    self.selected_game = next;
                    self.carousel_spring.set_target(next as f32);
                    self.pulse_focus();
                }
            }
            GameBarTab::Discord => {
                let next = (self.discord_focus as i32 + delta).rem_euclid(4) as usize;
                if next != self.discord_focus {
                    self.discord_focus = next;
                    self.pulse_focus();
                }
            }
        }
    }

    pub fn select_game(&mut self, idx: usize) {
        if idx < self.games.len() {
            self.selected_game = idx;
            self.carousel_spring.set_target(idx as f32);
            self.pulse_focus();
        }
    }

    pub fn scrub_carousel(&mut self, delta: f32) {
        if self.active_tab != GameBarTab::Games || self.games.is_empty() {
            return;
        }
        let max_idx = (self.games.len() - 1) as f32;
        let next = (self.carousel_spring.target + delta).clamp(0.0, max_idx);
        self.carousel_spring.set_target(next);
        self.selected_game = next.round() as usize;
    }

    pub fn pulse_focus(&mut self) {
        self.focus_pop_spring.value = 0.88;
        self.focus_pop_spring.velocity = 0.0;
        self.focus_pop_spring.set_target(1.0);
    }

    pub fn step(&mut self, dt_sec: f32) -> bool {
        self.step_with_eco(dt_sec, false)
    }

    pub fn step_with_eco(&mut self, dt_sec: f32, eco: bool) -> bool {
        let dt = dt_sec.clamp(0.0, 0.033);
        let carousel_p = if eco { SPRING_CAROUSEL.eco_softened() } else { SPRING_CAROUSEL };
        let focus_p = if eco { SPRING_FOCUS_POP.eco_softened() } else { SPRING_FOCUS_POP };
        self.carousel_spring.step(dt, carousel_p);
        let c_active = !self.carousel_spring.settle_if_close(0.002, 0.008);
        self.focus_pop_spring.step(dt, focus_p);
        let p_active = !self.focus_pop_spring.settle_if_close(0.003, 0.01);
        c_active || p_active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gamebar_carousel_spring_converges_and_clamps() {
        let mut gb = GameBarModel::new();
        gb.set_games(
            (0..5)
                .map(|i| GameEntry {
                    appid: i.to_string(),
                    title: format!("Game {i}"),
                    playtime_minutes: 120 * (i + 1),
                    last_played: 100,
                    cover_path: String::new(),
                    launch_uri: String::new(),
                    store: "steam".into(),
                    cover: None,
                    accent: None,
                })
                .collect(),
        );
        gb.step_tab(1);
        assert_eq!(gb.active_tab, GameBarTab::Games);
        gb.move_focus(1);
        gb.move_focus(1);
        assert_eq!(gb.selected_game, 2);
        for _ in 0..120 {
            if !gb.step(1.0 / 60.0) {
                break;
            }
        }
        assert!((gb.carousel_spring.value - 2.0).abs() < 0.02);
        gb.move_focus(10);
        assert_eq!(gb.selected_game, 4);
    }
}
