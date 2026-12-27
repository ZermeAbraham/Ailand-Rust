//! Customizable global hotkeys (`RegisterHotKey`) with conflict diagnostics and tray commands.

use ailand_core::{validate_hotkey_binding, GameBarTab, HotkeyAction, HotkeyValidation, IslandState, ThemeId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

use crate::tray::{
    CMD_OPEN_GAMEBAR, CMD_OPEN_SETTINGS, CMD_QUIT, CMD_THEME_AURA, CMD_THEME_GLASS,
    CMD_THEME_OLED, CMD_TOGGLE_EXPAND, CMD_TOGGLE_HDR, CMD_TOGGLE_PEEK,
};

use super::AppState;

impl AppState {
    pub(super) fn register_hotkeys(&mut self) {
        if self.hotkeys_registered {
            self.unregister_hotkeys();
        }
        self.hotkey_statuses.clear();
        for act in HotkeyAction::ALL {
            let b = self.model.settings.hotkeys.get(act);
            if b.is_empty() {
                self.hotkey_statuses.push((act, true, String::from("Sin asignar")));
                continue;
            }
            let val = validate_hotkey_binding(b);
            if val != HotkeyValidation::Valid {
                self.hotkey_statuses.push((
                    act,
                    false,
                    val.error_message().unwrap_or_else(|| "No válido".into()),
                ));
                continue;
            }
            let ok = unsafe {
                RegisterHotKey(Some(self.hwnd), act.id(), HOT_KEY_MODIFIERS(b.modifiers), b.vk).is_ok()
            };
            if ok {
                self.hotkey_statuses.push((act, true, String::from("Activo")));
            } else {
                self.hotkey_statuses.push((
                    act,
                    false,
                    format!("Conflicto con otra app ({})", b.format_label()),
                ));
            }
        }
        self.hotkeys_registered = true;
    }

    pub(super) fn unregister_hotkeys(&mut self) {
        if !self.hotkeys_registered {
            return;
        }
        for act in HotkeyAction::ALL {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), act.id());
            }
        }
        self.hotkeys_registered = false;
    }

    pub(super) fn on_hotkey(&mut self, id: i32) {
        let Some(act) = HotkeyAction::from_id(id) else {
            return;
        };
        match act {
            HotkeyAction::GameBar => self.toggle_gamebar(GameBarTab::Utilities),
            HotkeyAction::TogglePeek => self.toggle_manual_peek(),
            HotkeyAction::ToggleHdr => self.spawn_hdr_toggle(),
            HotkeyAction::Profile1 => self.apply_profile_slot(0),
            HotkeyAction::Profile2 => self.apply_profile_slot(1),
            HotkeyAction::Profile3 => self.apply_profile_slot(2),
            HotkeyAction::Profile4 => self.apply_profile_slot(3),
            HotkeyAction::Profile5 => self.apply_profile_slot(4),
            HotkeyAction::QuickAsk => {
                self.trigger_toast("Quick Ask", "Disponible en Fase D", 2.0);
            }
            HotkeyAction::Screenshot => {
                self.trigger_toast("Captura + OCR", "Disponible en Fase D", 2.0);
            }
            HotkeyAction::PasteOtp => {
                self.trigger_toast("Lector OTP", "Escucha en tiempo real en Fase C", 2.0);
            }
        }
    }

    fn apply_profile_slot(&mut self, slot: usize) {
        let Some(prof) = self.profiles.get(slot).cloned() else {
            self.trigger_toast("Pantallas", &format!("No hay perfil #{}", slot + 1), 2.0);
            return;
        };
        let is_tv = !self.model.settings.tv_profile_id.is_empty()
            && prof.id == self.model.settings.tv_profile_id;
        self.spawn_apply_profile(prof, Some(is_tv));
    }

    pub(super) fn toggle_manual_peek(&mut self) {
        if self.model.state == IslandState::Peek {
            self.model.manual_peek = false;
            self.model.peek_hover_wake = false;
            self.transition_to(IslandState::Compact);
        } else {
            self.model.manual_peek = true;
            self.model.peek_hover_wake = false;
            self.transition_to(IslandState::Peek);
        }
    }

    pub(super) fn on_command(&mut self, cmd: usize) {
        match cmd {
            CMD_TOGGLE_EXPAND => {
                if self.model.state == IslandState::Expanded {
                    let back = self.idle_return_state();
                    self.transition_to(back);
                } else {
                    self.transition_to(IslandState::Expanded);
                }
            }
            CMD_TOGGLE_PEEK => self.toggle_manual_peek(),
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
