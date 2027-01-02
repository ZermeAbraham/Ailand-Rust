//! Customizable global hotkeys (`RegisterHotKey`) with conflict diagnostics and tray commands.

use ailand_core::{validate_hotkey_binding, GameBarTab, HotkeyAction, HotkeyValidation, IslandState, ThemeId};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

const MOD_NOREPEAT: u32 = 0x4000;

use crate::tray::{
    CMD_OPEN_GAMEBAR, CMD_OPEN_ONBOARDING, CMD_OPEN_SETTINGS, CMD_QUIT, CMD_RECENTER,
    CMD_THEME_AURA, CMD_THEME_GLASS, CMD_THEME_OLED, CMD_TOGGLE_EXPAND, CMD_TOGGLE_HDR,
    CMD_TOGGLE_PEEK,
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
            if let Some(other) = self.model.settings.hotkeys.find_conflict(act, b) {
                self.hotkey_statuses.push((
                    act,
                    false,
                    format!("Duplicado con «{}»", other.label()),
                ));
                continue;
            }
            let ok = unsafe {
                RegisterHotKey(
                    Some(self.hwnd),
                    act.id(),
                    HOT_KEY_MODIFIERS(b.modifiers | MOD_NOREPEAT),
                    b.vk,
                )
                .is_ok()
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
        if id == super::modal_focus::HOTKEY_MODAL_ESC {
            match self.model.state {
                IslandState::QuickAsk => self.close_quick_ask(),
                IslandState::GameBar => self.close_gamebar(),
                _ => {}
            }
            return;
        }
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
            HotkeyAction::QuickAsk => self.toggle_quick_ask(""),
            HotkeyAction::Screenshot => self.open_screenshot_overlay(),
            HotkeyAction::PasteOtp => self.paste_last_otp(),
            HotkeyAction::DiscordVoice => self.trigger_discord_voice_action(),
            HotkeyAction::Vault => self.invoke_vault_from_hotkey(),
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
            CMD_OPEN_ONBOARDING => {
                self.model.onboarding_step = 0;
                self.transition_to(IslandState::Onboarding);
            }
            CMD_TOGGLE_HDR => self.spawn_hdr_toggle(),
            CMD_RECENTER => self.recenter_island(),
            CMD_THEME_GLASS => {
                self.model.theme = ThemeId::LiquidGlass;
                self.model.settings.theme = ThemeId::LiquidGlass;
                self.sync_oled_timer();
                self.persist_settings();
                self.refresh_telemetry();
                self.render_now(true);
            }
            CMD_THEME_AURA => {
                self.model.theme = ThemeId::AlbumAura;
                self.model.settings.theme = ThemeId::AlbumAura;
                self.sync_oled_timer();
                self.persist_settings();
                self.refresh_telemetry();
                self.render_now(true);
            }
            CMD_THEME_OLED => {
                self.model.theme = ThemeId::OledPure;
                self.model.settings.theme = ThemeId::OledPure;
                self.sync_oled_timer();
                self.persist_settings();
                self.refresh_telemetry();
                self.render_now(true);
            }
            CMD_QUIT => unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            _ => {}
        }
    }
}
