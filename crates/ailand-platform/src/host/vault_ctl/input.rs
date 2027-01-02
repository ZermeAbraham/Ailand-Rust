//! Vault keyboard focus, action dispatch, secure clipboard copy, and auto-type handlers.

use ailand_core::{ExpandedAction, HubTab, IslandState, VaultUiScreen};
use ailand_gaming::read_clipboard_text_win32;
use ailand_vault::{generate_password, generate_totp, wipe_string, PasswordOptions, SecretString};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_NOACTIVATE,
};

use crate::vault::{auto_type_with_mode, copy_secret_excluded, decide_autofill_mode};

use super::super::AppState;
use super::unix_now_secs;

impl AppState {
    pub(in crate::host) fn vault_has_text_focus(&self) -> bool {
        self.model.state == IslandState::Expanded
            && self.model.active_tab == HubTab::Vault
            && self.vault_state.text_focus_active
    }

    pub(in crate::host) fn set_vault_text_focus(&mut self, active: bool) {
        self.vault_state.text_focus_active = active;
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let next = if active {
                ex & !(WS_EX_NOACTIVATE.0 as isize)
            } else {
                ex | (WS_EX_NOACTIVATE.0 as isize)
            };
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            if active {
                let _ = SetForegroundWindow(self.hwnd);
            }
        }
    }

    pub(in crate::host) fn handle_vault_action(&mut self, action: ExpandedAction) {
        match action {
            ExpandedAction::VaultOpenSettings => {
                self.open_settings_vault();
                let back = self.idle_return_state();
                self.transition_to(back);
                return;
            }
            ExpandedAction::VaultFocusField(f) => {
                self.vault_state.replace_on_input = false;
                if let Some(ref mut vm) = self.model.vault {
                    vm.active_field = Some(f);
                    vm.error_text.clear();
                }
                self.set_vault_text_focus(true);
            }
            ExpandedAction::VaultToggleSearch => {
                let next = !self.vault_state.text_focus_active;
                self.set_vault_text_focus(next);
                if let Some(ref mut vm) = self.model.vault {
                    vm.search_active = next;
                }
            }
            ExpandedAction::VaultSubmit => {
                if self.vault_state.meta.is_some() && self.vault_state.session.is_none() {
                    self.spawn_vault_unlock_password();
                } else {
                    self.spawn_vault_setup_login();
                }
            }
            ExpandedAction::VaultHelloUnlock => {
                self.vault_state.hello_gate.record_click();
                self.spawn_vault_hello_unlock();
            }
            ExpandedAction::VaultSync => self.spawn_vault_sync(),
            ExpandedAction::VaultLock => self.lock_vault(Some("Bóveda bloqueada")),
            ExpandedAction::VaultSignOut => self.sign_out_vault(),
            ExpandedAction::VaultNewItem => {
                self.vault_state.edit_id = None;
                self.vault_state.edit_name.clear();
                self.vault_state.edit_uri = self
                    .vault_state
                    .last_context
                    .as_ref()
                    .and_then(|c| c.browser_url.clone())
                    .unwrap_or_default();
                self.vault_state.edit_user.clear();
                self.vault_state.edit_pass_input.clear();
                self.vault_state.edit_totp_input.clear();
                if let Some(ref mut vm) = self.model.vault {
                    vm.screen = VaultUiScreen::Edit;
                    vm.edit_is_new = true;
                    vm.active_field = Some(10);
                    vm.error_text.clear();
                }
                self.rebuild_vault_view_model();
                self.set_vault_text_focus(true);
            }
            ExpandedAction::VaultEditItem(vis) => {
                if let Some(item_idx) = self.resolve_vault_item_idx(vis) {
                    if let Some(ref sess) = self.vault_state.session {
                        let it = &sess.items[item_idx];
                        self.vault_state.edit_id = Some(it.id.clone());
                        self.vault_state.edit_name = it.name.clone();
                        self.vault_state.edit_uri =
                            it.uris.first().map(|u| u.uri.clone()).unwrap_or_default();
                        self.vault_state.edit_user = it.username.expose().to_string();
                        self.vault_state.edit_pass_input = it.password.clone_secret();
                        self.vault_state.edit_totp_input = it
                            .totp_seed
                            .as_ref()
                            .map(SecretString::clone_secret)
                            .unwrap_or_default();
                    }
                    if let Some(ref mut vm) = self.model.vault {
                        vm.screen = VaultUiScreen::Edit;
                        vm.active_field = Some(10);
                        vm.error_text.clear();
                    }
                    self.rebuild_vault_view_model();
                    self.set_vault_text_focus(true);
                }
            }
            ExpandedAction::VaultCancelEdit => {
                self.vault_state.edit_id = None;
                self.vault_state.edit_name.clear();
                self.vault_state.edit_uri.clear();
                self.vault_state.edit_user.clear();
                self.vault_state.edit_pass_input.clear();
                self.vault_state.edit_totp_input.clear();
                self.set_vault_text_focus(false);
                if let Some(ref mut vm) = self.model.vault {
                    vm.screen = VaultUiScreen::Unlocked;
                    vm.error_text.clear();
                }
                self.rebuild_vault_view_model();
            }
            ExpandedAction::VaultGenPassword => {
                if let Ok(pw) = generate_password(PasswordOptions::default()) {
                    self.vault_state.edit_pass_input = pw;
                    if let Some(ref mut vm) = self.model.vault {
                        vm.edit_pass_len = self.vault_state.edit_pass_input.char_count();
                    }
                }
            }
            ExpandedAction::VaultSaveEdit => self.spawn_vault_save_cipher(),
            ExpandedAction::VaultCopyUser(vis) => self.copy_vault_field(vis, 0),
            ExpandedAction::VaultCopyPass(vis) => self.copy_vault_field(vis, 1),
            ExpandedAction::VaultCopyTotp(vis) => self.copy_vault_field(vis, 2),
            ExpandedAction::VaultAutoType(vis) => self.run_vault_auto_type(vis),
            _ => {}
        }
        self.sync_vault_timers();
    }

    fn resolve_vault_item_idx(&self, vis: usize) -> Option<usize> {
        let scroll = self.model.vault.as_ref().map(|v| v.scroll).unwrap_or(0);
        self.vault_state.filtered_indices.get(scroll + vis).map(|&(i, _)| i)
    }

    fn copy_vault_field(&mut self, vis: usize, kind: u8) {
        let Some(idx) = self.resolve_vault_item_idx(vis) else { return };
        let (label, secret_val) = {
            let Some(ref mut sess) = self.vault_state.session else { return };
            sess.touch();
            let it = &sess.items[idx];
            match kind {
                0 => ("Usuario", it.username.clone_secret()),
                1 => ("Contraseña", it.password.clone_secret()),
                _ => {
                    let Some(ref seed) = it.totp_seed else { return };
                    match generate_totp(seed.expose(), unix_now_secs()) {
                        Ok(t) => ("TOTP", t.code),
                        Err(_) => return,
                    }
                }
            }
        };
        if let Some(seq) = copy_secret_excluded(self.hwnd, secret_val.expose()) {
            self.vault_state.pending_clip_clear_seq = Some(seq);
            self.arm_vault_clip_clear_timer();
            self.set_vault_autolock_timer(true);
            self.trigger_toast(
                "Vault",
                &format!("{label} copiado (sin Win+V · limpia en 30s)"),
                2.0,
            );
        }
    }

    fn run_vault_auto_type(&mut self, vis: usize) {
        let Some(idx) = self.resolve_vault_item_idx(vis) else { return };
        let target_hwnd = self
            .vault_state
            .last_context
            .as_ref()
            .map(|c| c.hwnd)
            .unwrap_or(0);
        let (user, pass) = {
            let Some(ref mut sess) = self.vault_state.session else { return };
            sess.touch();
            let it = &sess.items[idx];
            (it.username.clone_secret(), it.password.clone_secret())
        };
        let mode = decide_autofill_mode(
            self.vault_state.last_context.as_ref(),
            !user.is_empty(),
            !pass.is_empty(),
        );
        self.set_vault_text_focus(false);
        let ok = auto_type_with_mode(self.hwnd, target_hwnd, user.expose(), pass.expose(), mode);
        if ok {
            let back = self.idle_return_state();
            self.transition_to(back);
        } else {
            self.trigger_toast("Vault", "No se pudo devolver el foco a la app destino", 2.4);
        }
    }

    pub(in crate::host) fn on_vault_char(&mut self, ch_raw: usize) {
        let Some(ch) = char::from_u32(ch_raw as u32) else { return };
        if ch.is_control() {
            return;
        }
        let Some(screen) = self.model.vault.as_ref().map(|v| v.screen) else { return };
        if screen == VaultUiScreen::Unlocked {
            if self.vault_state.replace_on_input {
                self.vault_state.search_query.clear();
                self.vault_state.replace_on_input = false;
            }
            if self.vault_state.search_query.chars().count() < 32 {
                self.vault_state.search_query.push(ch);
                if let Some(ref mut vm) = self.model.vault {
                    vm.search_query = self.vault_state.search_query.clone();
                    vm.scroll = 0;
                }
                self.refresh_vault_rows();
                self.render_now(false);
            }
            return;
        }
        let field = self.model.vault.as_ref().and_then(|v| v.active_field).unwrap_or(2);
        if self.vault_state.replace_on_input {
            match field {
                0 => self.vault_state.server_input.clear(),
                1 => self.vault_state.email_input.clear(),
                2 => self.vault_state.master_pass_input.clear(),
                3 => self.vault_state.two_factor_input.clear(),
                10 => self.vault_state.edit_name.clear(),
                11 => self.vault_state.edit_uri.clear(),
                12 => self.vault_state.edit_user.clear(),
                13 => self.vault_state.edit_pass_input.clear(),
                _ => {}
            }
            self.vault_state.replace_on_input = false;
        }
        match field {
            0 if self.vault_state.server_input.chars().count() < 120 => self.vault_state.server_input.push(ch),
            1 if self.vault_state.email_input.chars().count() < 120 => self.vault_state.email_input.push(ch),
            2 if self.vault_state.master_pass_input.char_count() < 128 => self.vault_state.master_pass_input.push(ch),
            3 if self.vault_state.two_factor_input.chars().count() < 12 => self.vault_state.two_factor_input.push(ch),
            10 if self.vault_state.edit_name.chars().count() < 80 => self.vault_state.edit_name.push(ch),
            11 if self.vault_state.edit_uri.chars().count() < 160 => self.vault_state.edit_uri.push(ch),
            12 if self.vault_state.edit_user.chars().count() < 120 => self.vault_state.edit_user.push(ch),
            13 if self.vault_state.edit_pass_input.char_count() < 128 => self.vault_state.edit_pass_input.push(ch),
            _ => return,
        }
        self.rebuild_vault_view_model();
        self.render_now(false);
    }

    pub(in crate::host) fn on_vault_key_down(&mut self, vk: usize) {
        let Some(screen) = self.model.vault.as_ref().map(|v| v.screen) else { return };
        let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0 };
        match vk {
            0x41 if ctrl => {
                self.vault_state.replace_on_input = true;
            }
            0x56 if ctrl => {
                let Some(mut raw) = read_clipboard_text_win32(self.hwnd) else { return };
                let mut clean: String = raw.chars().filter(|c| !c.is_control()).collect();
                wipe_string(&mut raw);
                if clean.is_empty() {
                    return;
                }
                if screen == VaultUiScreen::Unlocked {
                    if self.vault_state.replace_on_input {
                        self.vault_state.search_query.clear();
                        self.vault_state.replace_on_input = false;
                    }
                    for ch in clean.chars() {
                        if self.vault_state.search_query.chars().count() >= 32 {
                            break;
                        }
                        self.vault_state.search_query.push(ch);
                    }
                    wipe_string(&mut clean);
                    if let Some(ref mut vm) = self.model.vault {
                        vm.search_query = self.vault_state.search_query.clone();
                        vm.scroll = 0;
                    }
                    self.refresh_vault_rows();
                } else {
                    let field = self.model.vault.as_ref().and_then(|v| v.active_field).unwrap_or(2);
                    if self.vault_state.replace_on_input {
                        match field {
                            0 => self.vault_state.server_input.clear(),
                            1 => self.vault_state.email_input.clear(),
                            2 => self.vault_state.master_pass_input.clear(),
                            3 => self.vault_state.two_factor_input.clear(),
                            10 => self.vault_state.edit_name.clear(),
                            11 => self.vault_state.edit_uri.clear(),
                            12 => self.vault_state.edit_user.clear(),
                            13 => self.vault_state.edit_pass_input.clear(),
                            _ => {}
                        }
                        self.vault_state.replace_on_input = false;
                    }
                    let push_str = |dst: &mut String, src: &str, cap: usize| {
                        for ch in src.chars() {
                            if dst.chars().count() >= cap {
                                break;
                            }
                            dst.push(ch);
                        }
                    };
                    match field {
                        0 => push_str(&mut self.vault_state.server_input, clean.trim(), 120),
                        1 => push_str(&mut self.vault_state.email_input, clean.trim(), 120),
                        2 => {
                            for ch in clean.chars() {
                                if self.vault_state.master_pass_input.char_count() >= 128 {
                                    break;
                                }
                                self.vault_state.master_pass_input.push(ch);
                            }
                        }
                        3 => push_str(&mut self.vault_state.two_factor_input, clean.trim(), 12),
                        10 => push_str(&mut self.vault_state.edit_name, clean.trim(), 80),
                        11 => push_str(&mut self.vault_state.edit_uri, clean.trim(), 160),
                        12 => push_str(&mut self.vault_state.edit_user, clean.trim(), 120),
                        13 => {
                            for ch in clean.chars() {
                                if self.vault_state.edit_pass_input.char_count() >= 128 {
                                    break;
                                }
                                self.vault_state.edit_pass_input.push(ch);
                            }
                        }
                        _ => {
                            wipe_string(&mut clean);
                            return;
                        }
                    }
                    wipe_string(&mut clean);
                    self.rebuild_vault_view_model();
                }
            }
            0x08 if ctrl => {
                if screen == VaultUiScreen::Unlocked {
                    self.vault_state.search_query.clear();
                    if let Some(ref mut vm) = self.model.vault {
                        vm.search_query.clear();
                        vm.scroll = 0;
                    }
                    self.refresh_vault_rows();
                } else {
                    let field = self.model.vault.as_ref().and_then(|v| v.active_field).unwrap_or(2);
                    match field {
                        0 => self.vault_state.server_input.clear(),
                        1 => self.vault_state.email_input.clear(),
                        2 => self.vault_state.master_pass_input.clear(),
                        3 => self.vault_state.two_factor_input.clear(),
                        10 => self.vault_state.edit_name.clear(),
                        11 => self.vault_state.edit_uri.clear(),
                        12 => self.vault_state.edit_user.clear(),
                        13 => self.vault_state.edit_pass_input.clear(),
                        _ => {}
                    }
                    self.rebuild_vault_view_model();
                }
            }
            0x1B => {
                if screen == VaultUiScreen::Edit {
                    self.handle_vault_action(ExpandedAction::VaultCancelEdit);
                } else {
                    self.set_vault_text_focus(false);
                }
            }
            0x09 => {
                let next = match (screen, self.model.vault.as_ref().and_then(|v| v.active_field)) {
                    (VaultUiScreen::Setup, Some(0)) => Some(1),
                    (VaultUiScreen::Setup, Some(1)) => Some(2),
                    (VaultUiScreen::Setup, Some(2)) => Some(3),
                    (VaultUiScreen::Setup, _) => Some(0),
                    (VaultUiScreen::Edit, Some(10)) => Some(11),
                    (VaultUiScreen::Edit, Some(11)) => Some(12),
                    (VaultUiScreen::Edit, Some(12)) => Some(13),
                    (VaultUiScreen::Edit, _) => Some(10),
                    _ => None,
                };
                if let (Some(n), Some(vm)) = (next, self.model.vault.as_mut()) {
                    vm.active_field = Some(n);
                }
            }
            0x0D => match screen {
                VaultUiScreen::Setup | VaultUiScreen::Locked => {
                    self.handle_vault_action(ExpandedAction::VaultSubmit);
                }
                VaultUiScreen::Edit => self.handle_vault_action(ExpandedAction::VaultSaveEdit),
                VaultUiScreen::Unlocked => self.set_vault_text_focus(false),
            },
            0x08 | 0x2E => {
                if screen == VaultUiScreen::Unlocked {
                    if self.vault_state.replace_on_input {
                        self.vault_state.search_query.clear();
                        self.vault_state.replace_on_input = false;
                    } else {
                        self.vault_state.search_query.pop();
                    }
                    if let Some(ref mut vm) = self.model.vault {
                        vm.search_query = self.vault_state.search_query.clone();
                        vm.scroll = 0;
                    }
                    self.refresh_vault_rows();
                } else {
                    let field = self.model.vault.as_ref().and_then(|v| v.active_field).unwrap_or(2);
                    if self.vault_state.replace_on_input {
                        match field {
                            0 => self.vault_state.server_input.clear(),
                            1 => self.vault_state.email_input.clear(),
                            2 => self.vault_state.master_pass_input.clear(),
                            3 => self.vault_state.two_factor_input.clear(),
                            10 => self.vault_state.edit_name.clear(),
                            11 => self.vault_state.edit_uri.clear(),
                            12 => self.vault_state.edit_user.clear(),
                            13 => self.vault_state.edit_pass_input.clear(),
                            _ => {}
                        }
                        self.vault_state.replace_on_input = false;
                    } else {
                        match field {
                            0 => { self.vault_state.server_input.pop(); }
                            1 => { self.vault_state.email_input.pop(); }
                            2 => { self.vault_state.master_pass_input.pop(); }
                            3 => { self.vault_state.two_factor_input.pop(); }
                            10 => { self.vault_state.edit_name.pop(); }
                            11 => { self.vault_state.edit_uri.pop(); }
                            12 => { self.vault_state.edit_user.pop(); }
                            13 => { self.vault_state.edit_pass_input.pop(); }
                            _ => {}
                        }
                    }
                    self.rebuild_vault_view_model();
                }
            }
            _ => return,
        }
        self.render_now(false);
    }
}
