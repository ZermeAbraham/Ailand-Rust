//! Global hotkeys (`RegisterHotKey`) and system tray command routing.

use ailand_core::{GameBarTab, IslandState, ThemeId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

use crate::tray::{
    CMD_MODE_ORB, CMD_OPEN_GAMEBAR, CMD_OPEN_SETTINGS, CMD_QUIT, CMD_THEME_AURA, CMD_THEME_GLASS,
    CMD_THEME_OLED, CMD_TOGGLE_EXPAND, CMD_TOGGLE_HDR,
};

use super::AppState;

const HK_GAMEBAR: i32 = 1; // Ctrl+Alt+G
const HK_ORB: i32 = 2; // Ctrl+Alt+S
const HK_HDR: i32 = 3; // Ctrl+Alt+Shift+H

impl AppState {
    pub(super) fn register_hotkeys(&mut self) {
        if self.hotkeys_registered {
            return;
        }
        let ca = MOD_CONTROL | MOD_ALT;
        let cas: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_ALT | MOD_SHIFT;
        unsafe {
            let _ = RegisterHotKey(Some(self.hwnd), HK_GAMEBAR, ca, b'G' as u32);
            let _ = RegisterHotKey(Some(self.hwnd), HK_ORB, ca, b'S' as u32);
            let _ = RegisterHotKey(Some(self.hwnd), HK_HDR, cas, b'H' as u32);
        }
        self.hotkeys_registered = true;
    }

    pub(super) fn unregister_hotkeys(&mut self) {
        if !self.hotkeys_registered {
            return;
        }
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), HK_GAMEBAR);
            let _ = UnregisterHotKey(Some(self.hwnd), HK_ORB);
            let _ = UnregisterHotKey(Some(self.hwnd), HK_HDR);
        }
        self.hotkeys_registered = false;
    }

    pub(super) fn on_hotkey(&mut self, id: i32) {
        match id {
            HK_GAMEBAR => self.toggle_gamebar(GameBarTab::Utilities),
            HK_ORB => self.transition_to(IslandState::Orb),
            HK_HDR => self.spawn_hdr_toggle(),
            _ => {}
        }
    }

    pub(super) fn on_command(&mut self, cmd: usize) {
        match cmd {
            CMD_TOGGLE_EXPAND => {
                if self.model.state == IslandState::Expanded {
                    self.transition_to(IslandState::Compact);
                } else {
                    self.transition_to(IslandState::Expanded);
                }
            }
            CMD_MODE_ORB => self.transition_to(IslandState::Orb),
            CMD_OPEN_GAMEBAR => self.toggle_gamebar(GameBarTab::Utilities),
            CMD_OPEN_SETTINGS => self.open_settings_window(),
            CMD_TOGGLE_HDR => self.spawn_hdr_toggle(),
            CMD_THEME_GLASS => {
                self.model.theme = ThemeId::LiquidGlass;
                self.model.settings.theme = ThemeId::LiquidGlass;
                self.sync_oled_timer();
                self.persist_settings();
                self.refresh_telemetry();
                let _ = self.render.render(&self.model, true);
            }
            CMD_THEME_AURA => {
                self.model.theme = ThemeId::AlbumAura;
                self.model.settings.theme = ThemeId::AlbumAura;
                self.sync_oled_timer();
                self.persist_settings();
                self.refresh_telemetry();
                let _ = self.render.render(&self.model, true);
            }
            CMD_THEME_OLED => {
                self.model.theme = ThemeId::OledPure;
                self.model.settings.theme = ThemeId::OledPure;
                self.sync_oled_timer();
                self.persist_settings();
                self.refresh_telemetry();
                let _ = self.render.render(&self.model, true);
            }
            CMD_QUIT => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            _ => {}
        }
    }
}
