//! Lazy Bitwarden / Vaultwarden host controller (`0 MB` extra & `0% CPU` when closed/locked).
//! Coordinates state, lifecycle, timers, and event dispatch; background workers live in
//! `workers.rs` and input/action handlers live in `input.rs`.

mod input;
mod workers;

use std::sync::mpsc::{self, Receiver};
use std::time::{SystemTime, UNIX_EPOCH};

use ailand_core::{HubTab, IslandState, VaultRowView, VaultUiScreen, VaultViewModel, VAULT_VISIBLE_ROWS};
use ailand_vault::{
    rank_items, totp_remaining_secs, ActiveContext, HelloWrappedKey, SealedVaultRecord,
    SecretString, VaultSession,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::vault::{
    capture_active_context, clear_clipboard_if_unchanged, delete_hello_tpm_key,
    is_hello_supported, HelloInteractionGate,
};

use super::{AppState, WM_APP_VAULT};

pub(super) const VAULT_CLIP_CLEAR_MS: u32 = 30_000;

pub(super) fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(super) enum VaultWorkerResult {
    HelloChecked(bool),
    SetupDone {
        record: SealedVaultRecord,
        session: VaultSession,
    },
    TwoFactorNeeded {
        server_url: String,
        email: String,
        providers: Vec<u8>,
    },
    NewDeviceNeeded {
        server_url: String,
        email: String,
    },
    Unlocked {
        session: VaultSession,
        new_hello: Option<HelloWrappedKey>,
    },
    Synced {
        encrypted_sync_json: String,
        new_access_token: Option<SecretString>,
        new_refresh_token: Option<SecretString>,
        items: Vec<ailand_vault::VaultItem>,
    },
    SavedCipher {
        encrypted_sync_json: String,
        items: Vec<ailand_vault::VaultItem>,
        msg: String,
    },
    Failed {
        msg: String,
        fallback_to_password: bool,
    },
}

/// Host-side Vault state. Zero secrets persist when locked or closed.
pub(crate) struct VaultHostState {
    pub(super) session: Option<VaultSession>,
    pub(super) record: Option<SealedVaultRecord>,
    pub(super) last_context: Option<ActiveContext>,
    pub(super) filtered_indices: Vec<(usize, bool)>,
    pub(super) hello_supported: Option<bool>,
    pub(super) hello_gate: HelloInteractionGate,
    pub(super) hello_in_flight: bool,
    pub(super) worker_rx: Option<Receiver<VaultWorkerResult>>,
    pub(super) pending_clip_clear_seq: Option<u32>,
    // Transient UI input buffers (wiped on leave/lock/submit)
    pub(super) server_input: String,
    pub(super) email_input: String,
    pub(super) two_factor_input: String,
    pub(super) master_pass_input: SecretString,
    pub(super) pending_device_id: Option<String>,
    pub(super) pending_new_device: bool,
    pub(super) pending_2fa_provider: u8,
    pub(super) edit_id: Option<String>,
    pub(super) edit_name: String,
    pub(super) edit_uri: String,
    pub(super) edit_user: String,
    pub(super) edit_pass_input: SecretString,
    pub(super) edit_totp_input: SecretString,
    pub(super) search_query: String,
    pub(super) text_focus_active: bool,
}

impl Default for VaultHostState {
    fn default() -> Self {
        Self {
            session: None,
            record: None,
            last_context: None,
            filtered_indices: Vec::new(),
            hello_supported: None,
            hello_gate: HelloInteractionGate::default(),
            hello_in_flight: false,
            worker_rx: None,
            pending_clip_clear_seq: None,
            server_input: String::from("https://vault.bitwarden.com"),
            email_input: String::new(),
            two_factor_input: String::new(),
            master_pass_input: SecretString::empty(),
            pending_device_id: None,
            pending_new_device: false,
            pending_2fa_provider: 0,
            edit_id: None,
            edit_name: String::new(),
            edit_uri: String::new(),
            edit_user: String::new(),
            edit_pass_input: SecretString::empty(),
            edit_totp_input: SecretString::empty(),
            search_query: String::new(),
            text_focus_active: false,
        }
    }
}

impl VaultHostState {
    pub(super) fn clear_transient_inputs(&mut self) {
        self.master_pass_input.clear();
        self.edit_pass_input.clear();
        self.edit_totp_input.clear();
        self.two_factor_input.clear();
        self.pending_device_id = None;
        self.pending_new_device = false;
        self.pending_2fa_provider = 0;
        self.edit_id = None;
        self.edit_name.clear();
        self.edit_uri.clear();
        self.edit_user.clear();
        self.search_query.clear();
        self.text_focus_active = false;
    }

    pub(super) fn is_busy(&self) -> bool {
        self.worker_rx.is_some()
    }
}

pub(super) fn post_vault_msg(hwnd_raw: isize) {
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd_raw as *mut _)),
            WM_APP_VAULT,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

impl AppState {
    fn ensure_vault_record_loaded(&mut self) {
        if self.vault_state.record.is_none() {
            if let Some(path) = SealedVaultRecord::default_path() {
                self.vault_state.record = SealedVaultRecord::load_from_path(&path);
                if let Some(ref rec) = self.vault_state.record {
                    self.vault_state.server_input = rec.server_url.clone();
                    self.vault_state.email_input = rec.email.clone();
                }
            }
        }
        if self.vault_state.hello_supported.is_none() && self.vault_state.worker_rx.is_none() {
            let hwnd_raw = self.hwnd.0 as isize;
            let (tx, rx) = mpsc::channel();
            self.vault_state.worker_rx = Some(rx);
            let _ = std::thread::Builder::new()
                .name("ailand-vault-hello-probe".into())
                .stack_size(256 * 1024)
                .spawn(move || {
                    let _ = tx.send(VaultWorkerResult::HelloChecked(is_hello_supported()));
                    post_vault_msg(hwnd_raw);
                });
        }
    }

    pub(super) fn invoke_vault_from_hotkey(&mut self) {
        if !self.model.settings.mod_vault {
            self.trigger_toast("Vault", "Módulo desactivado en Configuración → Integraciones", 2.4);
            return;
        }
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Vault {
            let back = self.idle_return_state();
            self.transition_to(back);
            return;
        }
        // Capture Level-A active window context ONCE before showing/activating the island.
        self.vault_state.last_context = Some(capture_active_context(self.hwnd));
        self.model.active_tab = HubTab::Vault;
        self.transition_to(IslandState::Expanded);
        if self.model.vault.is_some() {
            let focus_field = if self.vault_state.session.is_some() {
                None
            } else if self.vault_state.record.is_some() {
                Some(2)
            } else {
                Some(1)
            };
            if let Some(f) = focus_field {
                if let Some(ref mut vm) = self.model.vault {
                    vm.active_field = Some(f);
                }
                self.set_vault_text_focus(true);
            }
            self.render_now(true);
        }
    }

    pub(super) fn on_enter_vault_tab(&mut self, capture_context: bool) {
        if !self.model.settings.mod_vault {
            return;
        }
        if capture_context {
            self.vault_state.last_context = Some(capture_active_context(self.hwnd));
        }
        self.ensure_vault_record_loaded();
        self.rebuild_vault_view_model();
        self.sync_vault_timers();
    }

    pub(super) fn on_leave_vault_tab(&mut self) {
        if self.vault_state.text_focus_active {
            self.set_vault_text_focus(false);
        }
        self.vault_state.clear_transient_inputs();
        self.vault_state.filtered_indices.clear();
        self.vault_state.filtered_indices.shrink_to_fit();
        self.model.release_vault_view();
        self.set_vault_totp_timer(false);
        if self.vault_state.session.is_none() {
            self.vault_state.record = None;
            self.vault_state.last_context = None;
        }
    }

    pub(super) fn lock_vault(&mut self, reason: Option<&str>) {
        self.vault_state.session = None;
        self.vault_state.clear_transient_inputs();
        self.vault_state.filtered_indices.clear();
        self.vault_state.filtered_indices.shrink_to_fit();
        self.set_vault_autolock_timer(false);
        self.set_vault_totp_timer(false);
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Vault {
            self.rebuild_vault_view_model();
            if let Some(msg) = reason {
                if let Some(ref mut vm) = self.model.vault {
                    vm.status_hint = msg.to_string();
                }
            }
            self.render_now(false);
        } else {
            self.model.release_vault_view();
        }
        crate::memory::compact_heaps();
    }

    pub(super) fn sign_out_vault(&mut self) {
        self.vault_state.session = None;
        self.vault_state.record = None;
        self.vault_state.clear_transient_inputs();
        self.vault_state.filtered_indices.clear();
        if let Some(path) = SealedVaultRecord::default_path() {
            SealedVaultRecord::delete_file(&path);
        }
        let _ = std::thread::Builder::new()
            .name("ailand-vault-hello-del".into())
            .stack_size(256 * 1024)
            .spawn(delete_hello_tpm_key);
        self.set_vault_autolock_timer(false);
        self.set_vault_totp_timer(false);
        self.rebuild_vault_view_model();
        crate::memory::compact_heaps();
    }

    pub(super) fn on_vault_clip_clear_tick(&mut self) {
        if let Some(seq) = self.vault_state.pending_clip_clear_seq.take() {
            let _ = clear_clipboard_if_unchanged(self.hwnd, seq);
        }
    }

    pub(super) fn on_vault_totp_tick(&mut self) {
        if self.model.state != IslandState::Expanded
            || self.model.active_tab != HubTab::Vault
            || self.vault_state.session.is_none()
        {
            self.set_vault_totp_timer(false);
            return;
        }
        self.refresh_vault_rows();
        self.render_now(false);
    }

    pub(super) fn refresh_vault_rows(&mut self) {
        let now = unix_now_secs();
        let Some(ref session) = self.vault_state.session else {
            self.vault_state.filtered_indices.clear();
            return;
        };
        let ranked = rank_items(
            &session.items,
            self.vault_state.last_context.as_ref(),
            &self.vault_state.search_query,
        );
        self.vault_state.filtered_indices = ranked.iter().map(|&(idx, _, ex)| (idx, ex)).collect();
        let exact_count = ranked.iter().filter(|r| r.2).count();
        let rows: Vec<VaultRowView> = ranked
            .iter()
            .map(|&(idx, _sc, is_exact)| {
                let it = &session.items[idx];
                let rem = it
                    .totp_seed
                    .as_ref()
                    .and_then(|s| totp_remaining_secs(s.expose(), now))
                    .unwrap_or(0);
                VaultRowView {
                    name: it.name.clone(),
                    username: it.username.expose().to_string(),
                    domain_badge: it.display_domain().unwrap_or_default(),
                    is_exact_match: is_exact,
                    has_password: !it.password.is_empty(),
                    has_totp: it.has_totp(),
                    totp_remaining_secs: rem,
                    favorite: it.favorite,
                }
            })
            .collect();

        if let Some(ref mut vm) = self.model.vault {
            let max_sc = rows.len().saturating_sub(VAULT_VISIBLE_ROWS);
            vm.scroll = vm.scroll.min(max_sc);
            vm.context_exact_count = exact_count;
            vm.rows = rows;
        }
    }

    pub(super) fn rebuild_vault_view_model(&mut self) {
        let screen = if self.vault_state.session.is_some() {
            if self.vault_state.edit_id.is_some()
                || !self.vault_state.edit_name.is_empty()
                || self.model.vault.as_ref().is_some_and(|v| v.screen == VaultUiScreen::Edit)
            {
                VaultUiScreen::Edit
            } else {
                VaultUiScreen::Unlocked
            }
        } else if self.vault_state.record.is_some() {
            VaultUiScreen::Locked
        } else {
            VaultUiScreen::Setup
        };
        let prev_vm = self.model.vault.as_deref();
        let vm = VaultViewModel {
            screen,
            busy: self.vault_state.is_busy(),
            status_hint: prev_vm.map(|v| v.status_hint.clone()).unwrap_or_default(),
            error_text: prev_vm.map(|v| v.error_text.clone()).unwrap_or_default(),
            context_label: self
                .vault_state
                .last_context
                .as_ref()
                .map(ActiveContext::short_label)
                .unwrap_or_default(),
            context_exact_count: 0,
            server_input: self.vault_state.server_input.clone(),
            email_input: self.vault_state.email_input.clone(),
            two_factor_needed: prev_vm.is_some_and(|v| v.two_factor_needed),
            two_factor_input: self.vault_state.two_factor_input.clone(),
            master_pass_len: self.vault_state.master_pass_input.char_count(),
            hello_available: self.vault_state.hello_supported.unwrap_or(false)
                && self.model.settings.vault_hello_enabled,
            hello_enrolled: self
                .vault_state
                .record
                .as_ref()
                .is_some_and(|r| r.hello_wrapped_key.is_some()),
            search_query: self.vault_state.search_query.clone(),
            search_active: self.vault_state.text_focus_active && screen == VaultUiScreen::Unlocked,
            active_field: prev_vm.and_then(|v| v.active_field),
            scroll: prev_vm.map(|v| v.scroll).unwrap_or(0),
            rows: Vec::new(),
            edit_name: self.vault_state.edit_name.clone(),
            edit_uri: self.vault_state.edit_uri.clone(),
            edit_user: self.vault_state.edit_user.clone(),
            edit_pass_len: self.vault_state.edit_pass_input.char_count(),
            edit_totp_len: self.vault_state.edit_totp_input.char_count(),
            edit_is_new: self.vault_state.edit_id.is_none(),
        };
        self.model.vault = Some(Box::new(vm));
        if screen == VaultUiScreen::Unlocked {
            self.refresh_vault_rows();
        }
    }

    pub(super) fn sync_vault_timers(&mut self) {
        let unlocked = self.vault_state.session.is_some();
        self.set_vault_autolock_timer(unlocked);
        let want_totp = unlocked
            && self.model.state == IslandState::Expanded
            && self.model.active_tab == HubTab::Vault
            && self
                .model
                .vault
                .as_ref()
                .is_some_and(|v| v.screen == VaultUiScreen::Unlocked && v.visible_has_totp());
        self.set_vault_totp_timer(want_totp);
    }

    pub(super) fn on_vault_events(&mut self) {
        let Some(rx) = self.vault_state.worker_rx.take() else { return };
        let Ok(ev) = rx.try_recv() else {
            self.vault_state.worker_rx = Some(rx);
            return;
        };
        self.vault_state.hello_in_flight = false;
        match ev {
            VaultWorkerResult::HelloChecked(ok) => self.vault_state.hello_supported = Some(ok),
            VaultWorkerResult::TwoFactorNeeded { server_url, email, providers } => {
                self.vault_state.server_input = server_url;
                self.vault_state.email_input = email;
                let chosen = if providers.contains(&0) {
                    0
                } else if providers.contains(&1) {
                    1
                } else {
                    providers.first().copied().unwrap_or(0)
                };
                self.vault_state.pending_2fa_provider = chosen;
                self.vault_state.pending_new_device = false;
                if let Some(ref mut vm) = self.model.vault {
                    vm.two_factor_needed = true;
                    vm.active_field = Some(3);
                    vm.error_text = "Introduce tu código 2FA".into();
                }
                self.set_vault_text_focus(true);
            }
            VaultWorkerResult::NewDeviceNeeded { server_url, email } => {
                self.vault_state.server_input = server_url;
                self.vault_state.email_input = email;
                self.vault_state.pending_new_device = true;
                if let Some(ref mut vm) = self.model.vault {
                    vm.two_factor_needed = true;
                    vm.active_field = Some(3);
                    vm.error_text =
                        "Código enviado a tu correo · escríbelo en 2FA/Email y Enter".into();
                }
                self.set_vault_text_focus(true);
            }
            VaultWorkerResult::SetupDone { record, session } => {
                self.vault_state.master_pass_input.clear();
                self.vault_state.two_factor_input.clear();
                self.vault_state.pending_device_id = None;
                self.vault_state.pending_new_device = false;
                self.vault_state.pending_2fa_provider = 0;
                self.vault_state.record = Some(record);
                self.vault_state.session = Some(session);
                if let Some(ref mut vm) = self.model.vault {
                    vm.two_factor_needed = false;
                    vm.error_text.clear();
                }
                self.set_vault_text_focus(false);
            }
            VaultWorkerResult::Unlocked { session, new_hello } => {
                self.vault_state.master_pass_input.clear();
                if let Some(wrapped) = new_hello {
                    if let Some(ref mut rec) = self.vault_state.record {
                        rec.hello_wrapped_key = Some(wrapped);
                        if let Some(path) = SealedVaultRecord::default_path() {
                            let _ = rec.save_to_path(&path);
                        }
                    }
                }
                self.vault_state.session = Some(session);
                self.set_vault_text_focus(false);
            }
            VaultWorkerResult::Synced {
                encrypted_sync_json,
                new_access_token,
                new_refresh_token,
                items,
            } => {
                if let Some(ref mut rec) = self.vault_state.record {
                    rec.encrypted_sync_json = encrypted_sync_json;
                    if let Some(rt) = new_refresh_token.as_ref() {
                        rec.set_refresh_token(rt);
                    }
                    if let Some(path) = SealedVaultRecord::default_path() {
                        let _ = rec.save_to_path(&path);
                    }
                }
                if let Some(ref mut sess) = self.vault_state.session {
                    if let Some(at) = new_access_token {
                        sess.access_token = at;
                    }
                    sess.items = items;
                    sess.touch();
                }
                self.trigger_toast("Vault", "Bóveda sincronizada", 1.8);
            }
            VaultWorkerResult::SavedCipher { encrypted_sync_json, items, msg } => {
                if let Some(ref mut rec) = self.vault_state.record {
                    rec.encrypted_sync_json = encrypted_sync_json;
                    if let Some(path) = SealedVaultRecord::default_path() {
                        let _ = rec.save_to_path(&path);
                    }
                }
                if let Some(ref mut sess) = self.vault_state.session {
                    sess.items = items;
                    sess.touch();
                }
                self.vault_state.edit_id = None;
                self.vault_state.edit_name.clear();
                self.vault_state.edit_uri.clear();
                self.vault_state.edit_user.clear();
                self.vault_state.edit_pass_input.clear();
                self.vault_state.edit_totp_input.clear();
                self.set_vault_text_focus(false);
                if let Some(ref mut vm) = self.model.vault {
                    vm.screen = VaultUiScreen::Unlocked;
                }
                self.trigger_toast("Vault", &msg, 2.0);
            }
            VaultWorkerResult::Failed { msg, fallback_to_password } => {
                if fallback_to_password {
                    if let Some(ref mut vm) = self.model.vault {
                        vm.active_field = Some(2);
                        vm.error_text = msg;
                    }
                    self.set_vault_text_focus(true);
                } else if let Some(ref mut vm) = self.model.vault {
                    vm.error_text = msg;
                }
            }
        }
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Vault {
            self.rebuild_vault_view_model();
            self.render_now(false);
        }
        self.sync_vault_timers();
    }
}
