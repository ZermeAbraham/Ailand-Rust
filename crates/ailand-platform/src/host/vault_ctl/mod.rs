//! Lazy Bitwarden / Vaultwarden host controller (`0 MB` extra & `0% CPU` when closed/locked).
//! Coordinates state, lifecycle, timers, and event dispatch; background workers live in
//! `workers.rs` and input/action handlers live in `input.rs`.

mod input;
mod workers;

use std::sync::mpsc::{self, Receiver};
use std::time::{SystemTime, UNIX_EPOCH};

use ailand_core::{HubTab, IslandState, VaultRowView, VaultUiScreen, VaultViewModel, VAULT_VISIBLE_ROWS};
use ailand_render::VaultSettingsView;
use ailand_vault::{
    rank_items, totp_remaining_secs, ActiveContext, SealedVaultMeta, SealedVaultRecord,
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
    SetupDone {
        meta: SealedVaultMeta,
        session: VaultSession,
    },
    TwoFactorNeeded {
        server_url: String,
        email: String,
        providers: Vec<u8>,
        email_sent: bool,
    },
    Email2faSent,
    NewDeviceNeeded {
        server_url: String,
        email: String,
    },
    Unlocked {
        session: VaultSession,
        meta: SealedVaultMeta,
    },
    Synced {
        meta: SealedVaultMeta,
        new_access_token: Option<SecretString>,
        items: Vec<ailand_vault::VaultItem>,
    },
    SavedCipher {
        meta: SealedVaultMeta,
        items: Vec<ailand_vault::VaultItem>,
        msg: String,
    },
    Failed {
        msg: String,
        fallback_to_password: bool,
    },
}

/// Host-side Vault state. Zero secrets or 500+ KB sync JSON persist when locked or closed.
pub(crate) struct VaultHostState {
    pub(super) session: Option<VaultSession>,
    pub(super) meta: Option<SealedVaultMeta>,
    pub(super) last_context: Option<ActiveContext>,
    pub(super) quick_fill_item_idx: Option<usize>,
    pub(super) quick_fill_target_hwnd: isize,
    pub(super) filtered_indices: Vec<(usize, bool)>,
    pub(super) hello_supported: Option<bool>,
    pub(super) hello_gate: HelloInteractionGate,
    pub(super) hello_in_flight: bool,
    pub(super) hello_probe_rx: Option<Receiver<bool>>,
    pub(super) worker_rx: Option<Receiver<VaultWorkerResult>>,
    pub(super) pending_clip_clear_seq: Option<u32>,
    // Transient UI input buffers (wiped on leave/lock/submit)
    pub(super) server_input: String,
    pub(super) email_input: String,
    pub(super) two_factor_input: String,
    pub(super) master_pass_input: SecretString,
    pub(super) api_client_id_input: String,
    pub(super) api_client_secret_input: SecretString,
    pub(super) pending_device_id: Option<String>,
    pub(super) pending_new_device: bool,
    pub(super) pending_2fa_provider: u8,
    pub(super) has_email_2fa: bool,
    pub(super) settings_status: String,
    pub(super) settings_is_error: bool,
    pub(super) show_master_pass: bool,
    pub(super) replace_on_input: bool,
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
            meta: None,
            last_context: None,
            quick_fill_item_idx: None,
            quick_fill_target_hwnd: 0,
            filtered_indices: Vec::new(),
            hello_supported: None,
            hello_gate: HelloInteractionGate::default(),
            hello_in_flight: false,
            hello_probe_rx: None,
            worker_rx: None,
            pending_clip_clear_seq: None,
            server_input: String::from("https://vault.bitwarden.com"),
            email_input: String::new(),
            two_factor_input: String::new(),
            master_pass_input: SecretString::empty(),
            api_client_id_input: String::new(),
            api_client_secret_input: SecretString::empty(),
            pending_device_id: None,
            pending_new_device: false,
            pending_2fa_provider: 0,
            has_email_2fa: false,
            settings_status: String::new(),
            settings_is_error: false,
            show_master_pass: false,
            replace_on_input: false,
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
    pub(super) fn clear_settings_setup_secrets(&mut self) {
        self.master_pass_input.clear();
        self.two_factor_input.clear();
        self.api_client_secret_input.clear();
        self.pending_device_id = None;
        self.pending_new_device = false;
        self.pending_2fa_provider = 0;
        self.has_email_2fa = false;
        self.show_master_pass = false;
    }

    pub(super) fn clear_island_transient_inputs(&mut self, keep_settings_auth: bool) {
        if !keep_settings_auth {
            self.clear_settings_setup_secrets();
        }
        self.edit_pass_input.clear();
        self.edit_totp_input.clear();
        self.edit_id = None;
        self.edit_name.clear();
        self.edit_uri.clear();
        self.edit_user.clear();
        self.search_query.clear();
        self.text_focus_active = false;
        self.replace_on_input = false;
    }

    pub(super) fn clear_transient_inputs(&mut self) {
        self.clear_island_transient_inputs(false);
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
    /// Loads only lightweight metadata from `vault.sealed` without retaining `sync_json`
    /// and without spawning a Windows Hello WinRT probe.
    pub(super) fn refresh_vault_meta(&mut self) {
        if self.vault_state.meta.is_none() {
            if let Some(path) = SealedVaultRecord::default_path() {
                self.vault_state.meta = SealedVaultRecord::load_meta_from_path(&path);
                if let Some(ref meta) = self.vault_state.meta {
                    self.vault_state.server_input = meta.server_url.clone();
                    self.vault_state.email_input = meta.email.clone();
                }
            }
        }
    }

    pub(super) fn ensure_vault_hello_probed(&mut self) {
        if self.vault_state.hello_supported.is_none() && self.vault_state.hello_probe_rx.is_none() {
            let hwnd_raw = self.hwnd.0 as isize;
            let (tx, rx) = mpsc::channel();
            self.vault_state.hello_probe_rx = Some(rx);
            let _ = std::thread::Builder::new()
                .name("ailand-vault-hello-probe".into())
                .stack_size(256 * 1024)
                .spawn(move || {
                    let _ = tx.send(is_hello_supported());
                    post_vault_msg(hwnd_raw);
                });
        }
    }

    pub(super) fn build_vault_settings_view(&self) -> VaultSettingsView {
        let meta = self.vault_state.meta.as_ref();
        let connected = meta.is_some();
        let two_factor_needed = self.vault_state.has_email_2fa
            || self.vault_state.pending_2fa_provider != 0
            || self.vault_state.settings_status.contains("2FA");
        VaultSettingsView {
            connected,
            unlocked: self.vault_state.session.is_some(),
            busy: self.vault_state.is_busy(),
            server_url: self.vault_state.server_input.clone(),
            email: self.vault_state.email_input.clone(),
            master_pass_len: self.vault_state.master_pass_input.char_count(),
            show_master_pass: self.vault_state.show_master_pass,
            two_factor_needed,
            new_device_needed: self.vault_state.pending_new_device,
            has_email_2fa: self.vault_state.has_email_2fa,
            active_2fa_provider: self.vault_state.pending_2fa_provider,
            two_factor_code: self.vault_state.two_factor_input.clone(),
            api_client_id: self.vault_state.api_client_id_input.clone(),
            api_secret_set: !self.vault_state.api_client_secret_input.is_empty()
                || meta.is_some_and(|m| m.api_secret_set),
            hello_enrolled: meta.is_some_and(|m| m.hello_enrolled),
            item_count: self
                .vault_state
                .session
                .as_ref()
                .map(|s| s.items.len())
                .unwrap_or(0),
            status_text: self.vault_state.settings_status.clone(),
            is_error: self.vault_state.settings_is_error,
        }
    }

    pub(super) fn invoke_vault_from_hotkey(&mut self) {
        if !self.model.settings.mod_vault {
            self.trigger_toast("Vault", "Módulo desactivado en Configuración → Integraciones", 2.4);
            return;
        }
        if self.model.state == IslandState::Toast
            && self
                .model
                .toast
                .as_ref()
                .is_some_and(|t| t.kind == ailand_core::ToastKind::VaultFill)
        {
            self.paste_active_vault_quick_fill_now();
            return;
        }
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Vault {
            let back = self.idle_return_state();
            self.transition_to(back);
            return;
        }
        // Capture Level-A active window context ONCE before showing/activating the island.
        let ctx = capture_active_context(self.hwnd);
        let target_hwnd = ctx.hwnd;
        self.vault_state.last_context = Some(ctx);
        self.refresh_vault_meta();
        self.ensure_vault_hello_probed();

        if let Some(ref sess) = self.vault_state.session {
            let ranked = rank_items(&sess.items, self.vault_state.last_context.as_ref(), "");
            if let Some(&(item_idx, _score, true)) = ranked.first() {
                let exact_count = ranked.iter().filter(|r| r.2).count();
                self.show_vault_quick_fill_toast(item_idx, exact_count, target_hwnd);
                return;
            }
        }

        self.open_vault_expanded_from_quick_fill();
    }

    fn show_vault_quick_fill_toast(&mut self, item_idx: usize, exact_count: usize, target_hwnd: isize) {
        let Some(ref sess) = self.vault_state.session else { return };
        let Some(it) = sess.items.get(item_idx) else { return };
        let name = if it.name.trim().is_empty() {
            "Credencial"
        } else {
            it.name.trim()
        };
        let title = format!("Vault · {name}");
        let who = if !it.username.is_empty() {
            it.username.expose().to_string()
        } else {
            it.display_domain().unwrap_or_default()
        };
        let mode = crate::vault::decide_autofill_mode(
            self.vault_state.last_context.as_ref(),
            !it.username.is_empty(),
            !it.password.is_empty(),
        );
        let (btn_lbl, subtitle) = match mode {
            crate::vault::AutoFillMode::PasswordOnly => {
                let s = if exact_count > 1 {
                    format!("{who} · +{} · Clave", exact_count - 1)
                } else {
                    format!("{who} · Solo contraseña")
                };
                ("Clave", s)
            }
            crate::vault::AutoFillMode::UsernameOnly => {
                let s = if exact_count > 1 {
                    format!("{who} · +{} · Usuario", exact_count - 1)
                } else {
                    format!("{who} · Paso 1 (usuario)")
                };
                ("Correo", s)
            }
            crate::vault::AutoFillMode::Both => {
                let s = if exact_count > 1 {
                    format!("{who} · +{} más", exact_count - 1)
                } else {
                    format!("{who} · Usuario + clave")
                };
                ("Pegar", s)
            }
        };

        self.vault_state.quick_fill_item_idx = Some(item_idx);
        self.vault_state.quick_fill_target_hwnd = target_hwnd;
        if self.model.in_game_hidden || self.model.state == IslandState::GameBar {
            return;
        }
        self.leave_active_modal_state(IslandState::Toast);
        self.cancel_hover_timers();
        self.ensure_stage_mode(ailand_core::StageMode::FullStage);
        if !matches!(self.model.state, IslandState::Toast | IslandState::AppLaunch) {
            self.model.return_state = self.model.state;
        }
        self.model.app_launch = None;
        self.model.toast = Some(
            ailand_core::ToastData::with_kind(
                title,
                subtitle,
                20.0,
                ailand_core::ToastKind::VaultFill,
                None,
                None,
            )
            .with_action_label(btn_lbl)
            .with_secondary_action_label("Lista"),
        );
        self.model.transition_to(IslandState::Toast);
        self.render_now(true);
        self.sync_anim_timer();
        self.refresh_click_through_at_cursor();
    }

    pub(in crate::host) fn open_vault_expanded_from_quick_fill(&mut self) {
        self.vault_state.quick_fill_item_idx = None;
        self.vault_state.quick_fill_target_hwnd = 0;
        self.model.active_tab = HubTab::Vault;
        self.transition_to(IslandState::Expanded);
        self.refresh_vault_meta();
        self.ensure_vault_hello_probed();
        self.rebuild_vault_view_model();
        self.sync_vault_timers();
        if self.model.vault.is_some() {
            let focus_field = if self.vault_state.session.is_some() {
                None
            } else if self.vault_state.meta.is_some() {
                Some(2)
            } else {
                None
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

    pub(in crate::host) fn paste_active_vault_quick_fill_now(&mut self) {
        let Some(item_idx) = self.vault_state.quick_fill_item_idx.take() else {
            return;
        };
        let target_hwnd = std::mem::take(&mut self.vault_state.quick_fill_target_hwnd);
        let Some((user, pass)) = self.vault_state.session.as_mut().and_then(|sess| {
            sess.touch();
            let it = sess.items.get(item_idx)?;
            Some((it.username.clone_secret(), it.password.clone_secret()))
        }) else {
            self.trigger_toast("Vault", "Bóveda bloqueada", 2.0);
            return;
        };
        let mode = crate::vault::decide_autofill_mode(
            self.vault_state.last_context.as_ref(),
            !user.is_empty(),
            !pass.is_empty(),
        );
        let ok = crate::vault::auto_type_with_mode(
            self.hwnd,
            target_hwnd,
            user.expose(),
            pass.expose(),
            mode,
        );
        if ok {
            let back = self.idle_return_state();
            self.transition_to(back);
            self.render_now(true);
            self.sync_anim_timer();
        } else {
            self.trigger_toast("Vault", "No se pudo devolver el foco a la app destino", 2.4);
        }
    }

    pub(super) fn on_enter_vault_tab(&mut self, capture_context: bool) {
        if !self.model.settings.mod_vault {
            return;
        }
        if capture_context {
            self.vault_state.last_context = Some(capture_active_context(self.hwnd));
        }
        self.refresh_vault_meta();
        self.ensure_vault_hello_probed();
        self.rebuild_vault_view_model();
        self.sync_vault_timers();
    }

    pub(super) fn on_leave_vault_tab(&mut self) {
        if self.vault_state.text_focus_active {
            self.set_vault_text_focus(false);
        }
        let keep_settings_auth = self.settings_win.is_some();
        self.vault_state.clear_island_transient_inputs(keep_settings_auth);
        self.vault_state.filtered_indices.clear();
        self.vault_state.filtered_indices.shrink_to_fit();
        self.model.release_vault_view();
        self.set_vault_totp_timer(false);
        if self.vault_state.session.is_none() && !keep_settings_auth {
            self.vault_state.meta = None;
            self.vault_state.last_context = None;
        }
    }

    pub(super) fn lock_vault(&mut self, reason: Option<&str>) {
        self.vault_state.session = None;
        self.vault_state.quick_fill_item_idx = None;
        self.vault_state.quick_fill_target_hwnd = 0;
        self.vault_state.clear_transient_inputs();
        self.vault_state.filtered_indices.clear();
        self.vault_state.filtered_indices.shrink_to_fit();
        if self.settings_win.is_none() {
            self.vault_state.meta = None;
            self.vault_state.last_context = None;
        }
        self.set_vault_autolock_timer(false);
        self.set_vault_totp_timer(false);
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Vault {
            self.model.release_vault_view();
            self.model.active_tab = HubTab::Home;
            let back = self.idle_return_state();
            self.transition_to(back);
            if let Some(msg) = reason {
                self.trigger_toast("Vault", msg, 1.8);
            }
        } else {
            self.model.release_vault_view();
        }
        crate::memory::compact_heaps();
        if self.can_compact_idle_now() {
            self.arm_idle_trim();
        }
    }

    pub(super) fn sign_out_vault(&mut self) {
        self.vault_state.session = None;
        self.vault_state.meta = None;
        self.vault_state.quick_fill_item_idx = None;
        self.vault_state.quick_fill_target_hwnd = 0;
        self.vault_state.api_client_id_input.clear();
        self.vault_state.clear_transient_inputs();
        self.vault_state.settings_status = "Cuenta desvinculada".into();
        self.vault_state.settings_is_error = false;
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
        if self.settings_win.is_some() {
            self.push_settings_update(self.vault_state.settings_status.clone());
        }
        crate::memory::compact_heaps();
        if self.can_compact_idle_now() {
            self.arm_idle_trim();
        }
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
        } else if self.vault_state.meta.is_some() {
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
                .meta
                .as_ref()
                .is_some_and(|m| m.hello_enrolled),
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
        if let Some(hrx) = self.vault_state.hello_probe_rx.take() {
            if let Ok(ok) = hrx.try_recv() {
                self.vault_state.hello_supported = Some(ok);
                if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Vault {
                    self.rebuild_vault_view_model();
                    self.render_now(false);
                }
            } else {
                self.vault_state.hello_probe_rx = Some(hrx);
            }
        }
        let Some(rx) = self.vault_state.worker_rx.take() else { return };
        let Ok(ev) = rx.try_recv() else {
            self.vault_state.worker_rx = Some(rx);
            return;
        };
        self.vault_state.hello_in_flight = false;
        let mut settings_msg: Option<String> = None;
        match ev {
            VaultWorkerResult::Email2faSent => {
                self.vault_state.pending_2fa_provider = 1;
                self.vault_state.has_email_2fa = true;
                self.vault_state.pending_new_device = false;
                let msg = "Código 2FA enviado a tu correo · escríbelo y pulsa Conectar".to_string();
                self.vault_state.settings_status = msg.clone();
                self.vault_state.settings_is_error = false;
                settings_msg = Some(msg);
            }
            VaultWorkerResult::TwoFactorNeeded { server_url, email, providers, email_sent } => {
                self.vault_state.server_input = server_url;
                self.vault_state.email_input = email;
                let has_auth = providers.contains(&0);
                let has_email = providers.contains(&1);
                self.vault_state.has_email_2fa = has_email;
                let chosen = if email_sent && has_email {
                    1
                } else if has_auth {
                    0
                } else if has_email {
                    1
                } else {
                    providers.first().copied().unwrap_or(0)
                };
                self.vault_state.pending_2fa_provider = chosen;
                self.vault_state.pending_new_device = false;
                let msg = if email_sent {
                    "Código 2FA enviado a tu correo · escríbelo y pulsa Conectar"
                } else if has_auth && has_email {
                    "Introduce código de tu app 2FA (o pulsa Email 2FA)"
                } else {
                    "Introduce tu código 2FA y pulsa Conectar"
                }
                .to_string();
                self.vault_state.settings_status = msg.clone();
                self.vault_state.settings_is_error = false;
                settings_msg = Some(msg.clone());
                if let Some(ref mut vm) = self.model.vault {
                    vm.two_factor_needed = true;
                    vm.error_text = msg;
                }
            }
            VaultWorkerResult::NewDeviceNeeded { server_url, email } => {
                self.vault_state.server_input = server_url;
                self.vault_state.email_input = email;
                self.vault_state.pending_new_device = true;
                let msg = "Nuevo dispositivo · revisa tu correo, escribe el código y pulsa Conectar".to_string();
                self.vault_state.settings_status = msg.clone();
                self.vault_state.settings_is_error = false;
                settings_msg = Some(msg.clone());
                if let Some(ref mut vm) = self.model.vault {
                    vm.two_factor_needed = true;
                    vm.error_text = msg;
                }
            }
            VaultWorkerResult::SetupDone { meta, session } => {
                let count = session.items.len();
                self.vault_state.clear_settings_setup_secrets();
                self.vault_state.email_input = meta.email.clone();
                self.vault_state.server_input = meta.server_url.clone();
                self.vault_state.meta = Some(meta);
                self.vault_state.session = Some(session);
                let msg = format!("Bóveda conectada · {count} credenciales sincronizadas");
                self.vault_state.settings_status = msg.clone();
                self.vault_state.settings_is_error = false;
                settings_msg = Some(msg);
                if let Some(ref mut vm) = self.model.vault {
                    vm.two_factor_needed = false;
                    vm.error_text.clear();
                }
                self.set_vault_text_focus(false);
                self.trigger_toast("Vault", &self.vault_state.settings_status.clone(), 2.2);
            }
            VaultWorkerResult::Unlocked { session, meta } => {
                self.vault_state.master_pass_input.clear();
                self.vault_state.meta = Some(meta);
                self.vault_state.session = Some(session);
                self.set_vault_text_focus(false);
            }
            VaultWorkerResult::Synced {
                meta,
                new_access_token,
                items,
            } => {
                let count = items.len();
                self.vault_state.meta = Some(meta);
                if let Some(ref mut sess) = self.vault_state.session {
                    if let Some(at) = new_access_token {
                        sess.access_token = at;
                    }
                    sess.items = items;
                    sess.touch();
                }
                let msg = format!("Bóveda sincronizada ({count} entradas)");
                self.vault_state.settings_status = msg.clone();
                self.vault_state.settings_is_error = false;
                settings_msg = Some(msg);
                self.trigger_toast("Vault", "Bóveda sincronizada", 1.8);
            }
            VaultWorkerResult::SavedCipher { meta, items, msg } => {
                self.vault_state.meta = Some(meta);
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
                self.vault_state.settings_status = msg.clone();
                self.vault_state.settings_is_error = true;
                settings_msg = Some(msg.clone());
                let is_locked_island = self
                    .model
                    .vault
                    .as_ref()
                    .is_some_and(|v| v.screen == VaultUiScreen::Locked);
                if is_locked_island {
                    self.vault_state.master_pass_input.clear();
                }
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
        if self.settings_win.is_some() {
            let status = settings_msg.unwrap_or_else(|| self.vault_state.settings_status.clone());
            self.push_settings_update(status);
        }
        if self.model.state == IslandState::Expanded && self.model.active_tab == HubTab::Vault {
            self.rebuild_vault_view_model();
            self.render_now(false);
        }
        self.sync_vault_timers();
    }
}
