//! Background worker thread spawns for Bitwarden / Vaultwarden login, unlock, Hello TPM,
//! sync, and cipher save operations (never blocks the UI thread).

use std::sync::mpsc;
use std::time::Instant;

use ailand_vault::{
    create_cipher, decrypt_protected_symmetric_key, decrypt_sync_ciphers, derive_master_key,
    derive_master_password_hash, encrypt_draft_to_cipher_json, generate_device_id, login,
    prelogin, refresh_access_token, stretch_master_key, sync_raw, update_cipher, LoginOutcome,
    LoginSecondStep, SealedVaultRecord, SecretString, ServerEndpoints, SymmetricKey, VaultDraft,
    VaultSession,
};

use crate::vault::{enroll_hello_tpm, unlock_hello_tpm};

use super::super::AppState;
use super::{post_vault_msg, VaultWorkerResult};

impl AppState {
    pub(super) fn spawn_vault_setup_login(&mut self) {
        if self.vault_state.is_busy() {
            return;
        }
        let server_url = self.vault_state.server_input.trim().to_string();
        let email = self.vault_state.email_input.trim().to_string();
        let password = self.vault_state.master_pass_input.clone_secret();
        let two_fa = self.vault_state.two_factor_input.trim().to_string();
        if email.is_empty() || password.is_empty() {
            if let Some(ref mut vm) = self.model.vault {
                vm.error_text = "Completa correo y contraseña maestra".into();
            }
            return;
        }
        let enroll_hello = self.vault_state.hello_supported.unwrap_or(false)
            && self.model.settings.vault_hello_enabled;
        let device_id = match self.vault_state.pending_device_id.clone() {
            Some(id) => id,
            None => match generate_device_id() {
                Ok(id) => {
                    self.vault_state.pending_device_id = Some(id.clone());
                    id
                }
                Err(e) => {
                    if let Some(ref mut vm) = self.model.vault {
                        vm.error_text = e.to_string();
                    }
                    return;
                }
            },
        };
        let pending_new_device = self.vault_state.pending_new_device;
        let pending_2fa_provider = self.vault_state.pending_2fa_provider;
        let hwnd_raw = self.hwnd.0 as isize;
        let (tx, rx) = mpsc::channel();
        self.vault_state.worker_rx = Some(rx);
        if let Some(ref mut vm) = self.model.vault {
            vm.busy = true;
            vm.error_text.clear();
            vm.status_hint = "Autenticando con servidor…".into();
        }

        let _ = std::thread::Builder::new()
            .name("ailand-vault-login".into())
            .stack_size(1024 * 1024)
            .spawn(move || {
                let res = (|| -> Result<VaultWorkerResult, String> {
                    let ep = ServerEndpoints::from_base_url(&server_url).map_err(|e| e.to_string())?;
                    let kdf = prelogin(&ep, &email).map_err(|e| e.to_string())?;
                    let mk = derive_master_key(&email, &password, kdf).map_err(|e| e.to_string())?;
                    let hp = derive_master_password_hash(&mk, &password).map_err(|e| e.to_string())?;
                    let second_step = if pending_new_device && !two_fa.is_empty() {
                        LoginSecondStep::NewDeviceOtp(&two_fa)
                    } else if !two_fa.is_empty() {
                        LoginSecondStep::TwoFactor {
                            code: &two_fa,
                            provider: pending_2fa_provider,
                        }
                    } else {
                        LoginSecondStep::None
                    };
                    match login(&ep, &email, &hp, &device_id, second_step)
                        .map_err(|e| e.to_string())?
                    {
                        LoginOutcome::TwoFactorRequired { providers } => {
                            Ok(VaultWorkerResult::TwoFactorNeeded { server_url, email, providers })
                        }
                        LoginOutcome::NewDeviceVerificationRequired => {
                            Ok(VaultWorkerResult::NewDeviceNeeded { server_url, email })
                        }
                        LoginOutcome::Authenticated(resp) => {
                            let stretched = stretch_master_key(&mk).map_err(|e| e.to_string())?;
                            let sym_key = decrypt_protected_symmetric_key(&resp.protected_key, &stretched)
                                .map_err(|e| e.to_string())?;
                            let enc_sync = sync_raw(&ep, &resp.access_token).map_err(|e| e.to_string())?;
                            let items = decrypt_sync_ciphers(&enc_sync, &sym_key).map_err(|e| e.to_string())?;
                            let hello_wrapped_key = if enroll_hello {
                                enroll_hello_tpm(&sym_key).ok()
                            } else {
                                None
                            };
                            let mut rec = SealedVaultRecord {
                                server_url,
                                email,
                                device_id,
                                kdf: resp.kdf.unwrap_or(kdf),
                                protected_key: resp.protected_key,
                                encrypted_sync_json: enc_sync,
                                hello_wrapped_key,
                                dpapi_refresh_token: None,
                            };
                            if let Some(rt) = resp.refresh_token.as_ref() {
                                rec.set_refresh_token(rt);
                            }
                            if let Some(path) = SealedVaultRecord::default_path() {
                                let _ = rec.save_to_path(&path);
                            }
                            Ok(VaultWorkerResult::SetupDone {
                                record: rec,
                                session: VaultSession::new(sym_key, resp.access_token, items),
                            })
                        }
                    }
                })();
                let msg = res.unwrap_or_else(|e| VaultWorkerResult::Failed {
                    msg: e,
                    fallback_to_password: false,
                });
                let _ = tx.send(msg);
                post_vault_msg(hwnd_raw);
            });
    }

    pub(super) fn spawn_vault_unlock_password(&mut self) {
        if self.vault_state.is_busy() {
            return;
        }
        let Some(rec) = self.vault_state.record.clone() else { return };
        let password = self.vault_state.master_pass_input.clone_secret();
        if password.is_empty() {
            if let Some(ref mut vm) = self.model.vault {
                vm.error_text = "Escribe tu contraseña maestra".into();
            }
            return;
        }
        let want_enroll = self.vault_state.hello_supported.unwrap_or(false)
            && self.model.settings.vault_hello_enabled
            && rec.hello_wrapped_key.is_none();
        let hwnd_raw = self.hwnd.0 as isize;
        let (tx, rx) = mpsc::channel();
        self.vault_state.worker_rx = Some(rx);
        if let Some(ref mut vm) = self.model.vault {
            vm.busy = true;
            vm.error_text.clear();
            vm.status_hint = "Derivando clave local…".into();
        }

        let _ = std::thread::Builder::new()
            .name("ailand-vault-unlock".into())
            .stack_size(1024 * 1024)
            .spawn(move || {
                let res = (|| -> Result<VaultWorkerResult, String> {
                    let mk = derive_master_key(&rec.email, &password, rec.kdf).map_err(|e| e.to_string())?;
                    let stretched = stretch_master_key(&mk).map_err(|e| e.to_string())?;
                    let sym_key = decrypt_protected_symmetric_key(&rec.protected_key, &stretched)
                        .map_err(|_| "Contraseña maestra incorrecta".to_string())?;
                    let items = if rec.encrypted_sync_json.is_empty() {
                        Vec::new()
                    } else {
                        decrypt_sync_ciphers(&rec.encrypted_sync_json, &sym_key).map_err(|e| e.to_string())?
                    };
                    let new_hello = if want_enroll {
                        enroll_hello_tpm(&sym_key).ok()
                    } else {
                        None
                    };
                    Ok(VaultWorkerResult::Unlocked {
                        session: VaultSession::new(sym_key, SecretString::empty(), items),
                        new_hello,
                    })
                })();
                let msg = res.unwrap_or_else(|e| VaultWorkerResult::Failed {
                    msg: e,
                    fallback_to_password: false,
                });
                let _ = tx.send(msg);
                post_vault_msg(hwnd_raw);
            });
    }

    pub(super) fn spawn_vault_hello_unlock(&mut self) {
        if self.vault_state.is_busy() || self.vault_state.hello_in_flight {
            return;
        }
        // Strict <3 s explicit click gate before invoking TPM prompt.
        if !self.vault_state.hello_gate.consume_if_fresh(Instant::now()) {
            return;
        }
        let Some(rec) = self.vault_state.record.clone() else { return };
        let Some(wrapped) = rec.hello_wrapped_key.clone() else { return };

        self.vault_state.hello_in_flight = true;
        let hwnd_raw = self.hwnd.0 as isize;
        let (tx, rx) = mpsc::channel();
        self.vault_state.worker_rx = Some(rx);
        if let Some(ref mut vm) = self.model.vault {
            vm.busy = true;
            vm.error_text.clear();
            vm.status_hint = "Esperando confirmación Windows Hello (TPM)…".into();
        }

        let _ = std::thread::Builder::new()
            .name("ailand-vault-hello".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let res = (|| -> Result<VaultWorkerResult, String> {
                    let sym_key = unlock_hello_tpm(&wrapped).map_err(|e| e.to_string())?;
                    let items = if rec.encrypted_sync_json.is_empty() {
                        Vec::new()
                    } else {
                        decrypt_sync_ciphers(&rec.encrypted_sync_json, &sym_key).map_err(|e| e.to_string())?
                    };
                    Ok(VaultWorkerResult::Unlocked {
                        session: VaultSession::new(sym_key, SecretString::empty(), items),
                        new_hello: None,
                    })
                })();
                let msg = res.unwrap_or_else(|e| VaultWorkerResult::Failed {
                    msg: e,
                    fallback_to_password: true,
                });
                let _ = tx.send(msg);
                post_vault_msg(hwnd_raw);
            });
    }

    pub(super) fn spawn_vault_sync(&mut self) {
        if self.vault_state.is_busy() {
            return;
        }
        let Some(rec) = self.vault_state.record.clone() else { return };
        let Some(ref sess) = self.vault_state.session else { return };
        let sym_copy = SymmetricKey::from_64(sess.sym_key.to_64_wiped().expose()).unwrap();
        let token = sess.access_token.clone_secret();
        let refresh = rec.get_refresh_token();
        let hwnd_raw = self.hwnd.0 as isize;
        let (tx, rx) = mpsc::channel();
        self.vault_state.worker_rx = Some(rx);
        if let Some(ref mut vm) = self.model.vault {
            vm.busy = true;
            vm.status_hint = "Sincronizando…".into();
        }

        let _ = std::thread::Builder::new()
            .name("ailand-vault-sync".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let res = (|| -> Result<VaultWorkerResult, String> {
                    let ep = ServerEndpoints::from_base_url(&rec.server_url).map_err(|e| e.to_string())?;
                    let mut active_tok = token;
                    let mut new_acc = None;
                    let mut new_ref = None;
                    let sync_res = if active_tok.is_empty() {
                        Err(ailand_vault::VaultError::Auth("empty"))
                    } else {
                        sync_raw(&ep, &active_tok)
                    };
                    let enc_sync = match sync_res {
                        Ok(s) => s,
                        Err(_) => {
                            let Some(rt) = refresh.as_ref() else {
                                return Err("Sesión expirada — reconecta tu cuenta".into());
                            };
                            let (at, nr) = refresh_access_token(&ep, rt).map_err(|e| e.to_string())?;
                            active_tok = at.clone_secret();
                            new_acc = Some(at);
                            new_ref = nr;
                            sync_raw(&ep, &active_tok).map_err(|e| e.to_string())?
                        }
                    };
                    let items = decrypt_sync_ciphers(&enc_sync, &sym_copy).map_err(|e| e.to_string())?;
                    Ok(VaultWorkerResult::Synced {
                        encrypted_sync_json: enc_sync,
                        new_access_token: new_acc,
                        new_refresh_token: new_ref,
                        items,
                    })
                })();
                let msg = res.unwrap_or_else(|e| VaultWorkerResult::Failed {
                    msg: e,
                    fallback_to_password: false,
                });
                let _ = tx.send(msg);
                post_vault_msg(hwnd_raw);
            });
    }

    pub(super) fn spawn_vault_save_cipher(&mut self) {
        if self.vault_state.is_busy() {
            return;
        }
        let Some(rec) = self.vault_state.record.clone() else { return };
        let Some(ref sess) = self.vault_state.session else { return };
        if self.vault_state.edit_name.trim().is_empty() {
            if let Some(ref mut vm) = self.model.vault {
                vm.error_text = "Escribe un nombre para la entrada".into();
            }
            return;
        }
        let sym_copy = SymmetricKey::from_64(sess.sym_key.to_64_wiped().expose()).unwrap();
        let token = sess.access_token.clone_secret();
        let refresh = rec.get_refresh_token();
        let draft = VaultDraft {
            id: self.vault_state.edit_id.clone(),
            folder_id: None,
            name: self.vault_state.edit_name.clone(),
            uri: self.vault_state.edit_uri.clone(),
            username: SecretString::from_str_copy(&self.vault_state.edit_user),
            password: self.vault_state.edit_pass_input.clone_secret(),
            totp_seed: (!self.vault_state.edit_totp_input.is_empty())
                .then(|| self.vault_state.edit_totp_input.clone_secret()),
            notes: SecretString::empty(),
            favorite: false,
        };
        let hwnd_raw = self.hwnd.0 as isize;
        let (tx, rx) = mpsc::channel();
        self.vault_state.worker_rx = Some(rx);
        if let Some(ref mut vm) = self.model.vault {
            vm.busy = true;
            vm.error_text.clear();
        }

        let _ = std::thread::Builder::new()
            .name("ailand-vault-save".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let res = (|| -> Result<VaultWorkerResult, String> {
                    let ep = ServerEndpoints::from_base_url(&rec.server_url).map_err(|e| e.to_string())?;
                    let mut active_tok = token;
                    if active_tok.is_empty() {
                        let Some(rt) = refresh.as_ref() else {
                            return Err("Sesión expirada — sincroniza o reconecta".into());
                        };
                        let (at, _) = refresh_access_token(&ep, rt).map_err(|e| e.to_string())?;
                        active_tok = at;
                    }
                    let body = encrypt_draft_to_cipher_json(&draft, &sym_copy).map_err(|e| e.to_string())?;
                    let msg = if let Some(ref cid) = draft.id {
                        update_cipher(&ep, &active_tok, cid, &body).map_err(|e| e.to_string())?;
                        "Credencial actualizada".to_string()
                    } else {
                        let _ = create_cipher(&ep, &active_tok, &body).map_err(|e| e.to_string())?;
                        "Credencial creada".to_string()
                    };
                    let enc_sync = sync_raw(&ep, &active_tok).map_err(|e| e.to_string())?;
                    let items = decrypt_sync_ciphers(&enc_sync, &sym_copy).map_err(|e| e.to_string())?;
                    Ok(VaultWorkerResult::SavedCipher { encrypted_sync_json: enc_sync, items, msg })
                })();
                let msg = res.unwrap_or_else(|e| VaultWorkerResult::Failed {
                    msg: e,
                    fallback_to_password: false,
                });
                let _ = tx.send(msg);
                post_vault_msg(hwnd_raw);
            });
    }
}
