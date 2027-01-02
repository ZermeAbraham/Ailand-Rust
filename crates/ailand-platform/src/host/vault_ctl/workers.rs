//! Background worker thread spawns for Bitwarden / Vaultwarden login, unlock, Hello TPM,
//! sync, and cipher save operations (never blocks the UI thread).

use std::sync::mpsc;
use std::time::Instant;

use ailand_vault::{
    create_cipher, decrypt_protected_symmetric_key, decrypt_sync_ciphers, derive_master_key,
    derive_master_password_hash, encrypt_draft_to_cipher_json, extract_sync_profile_info,
    generate_device_id, login, login_with_api_key, prelogin, refresh_access_token,
    send_two_factor_email, stretch_master_key, sync_raw, update_cipher, KdfConfig, LoginOutcome,
    LoginSecondStep, SealedVaultRecord, SecretString, ServerEndpoints, VaultDraft, VaultSession,
};

fn format_kdf_tag(kdf: KdfConfig) -> String {
    match kdf {
        KdfConfig::Pbkdf2Sha256 { iterations } => {
            if iterations >= 1000 && iterations % 1000 == 0 {
                format!("PBKDF2 {}k", iterations / 1000)
            } else {
                format!("PBKDF2 {iterations}")
            }
        }
        KdfConfig::Argon2id { iterations, memory_mb, parallelism } => {
            format!("Argon2id {memory_mb}MB/{iterations}/{parallelism}")
        }
    }
}

use crate::vault::{enroll_hello_tpm, is_hello_supported, unlock_hello_tpm};

use super::super::AppState;
use super::{post_vault_msg, VaultWorkerResult};

impl AppState {
    pub(in crate::host) fn spawn_vault_setup_login(&mut self) {
        if self.vault_state.is_busy() {
            return;
        }
        let server_url = self.vault_state.server_input.trim().to_string();
        let email = self.vault_state.email_input.trim().to_string();
        let password = self.vault_state.master_pass_input.clone_secret();
        let two_fa = self.vault_state.two_factor_input.trim().to_string();
        if email.is_empty() || password.is_empty() {
            let msg = "Completa correo y contraseña maestra".to_string();
            self.vault_state.settings_status = msg.clone();
            self.vault_state.settings_is_error = true;
            if let Some(ref mut vm) = self.model.vault {
                vm.error_text = msg.clone();
            }
            if self.settings_win.is_some() {
                self.push_settings_update(msg);
            }
            return;
        }
        let want_hello = self.model.settings.vault_hello_enabled;
        let cached_hello = self.vault_state.hello_supported;
        let device_id = match self.vault_state.pending_device_id.clone() {
            Some(id) => id,
            None => match generate_device_id() {
                Ok(id) => {
                    self.vault_state.pending_device_id = Some(id.clone());
                    id
                }
                Err(e) => {
                    let msg = e.to_string();
                    self.vault_state.settings_status = msg.clone();
                    self.vault_state.settings_is_error = true;
                    if let Some(ref mut vm) = self.model.vault {
                        vm.error_text = msg.clone();
                    }
                    if self.settings_win.is_some() {
                        self.push_settings_update(msg);
                    }
                    return;
                }
            },
        };
        let pending_new_device = self.vault_state.pending_new_device;
        let pending_2fa_provider = self.vault_state.pending_2fa_provider;
        self.vault_state.show_master_pass = false;
        let hwnd_raw = self.hwnd.0 as isize;
        let (tx, rx) = mpsc::channel();
        self.vault_state.worker_rx = Some(rx);
        self.vault_state.settings_status = "Autenticando con servidor…".into();
        self.vault_state.settings_is_error = false;
        if let Some(ref mut vm) = self.model.vault {
            vm.busy = true;
            vm.error_text.clear();
            vm.status_hint = "Autenticando con servidor…".into();
        }
        if self.settings_win.is_some() {
            self.push_settings_update(self.vault_state.settings_status.clone());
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
                    let kdf_tag = format_kdf_tag(kdf);
                    match login(&ep, &email, &hp, &device_id, second_step).map_err(|e| {
                        let mut m = e.to_string();
                        let low = m.to_ascii_lowercase();
                        if (low.contains("incorrect") || low.contains("invalid_username_or_password"))
                            && ep.identity_url == "https://identity.bitwarden.com"
                        {
                            m.push_str(" (¿EU .eu?)");
                        }
                        m.push_str(&format!(" [{kdf_tag}]"));
                        m
                    })? {
                        LoginOutcome::TwoFactorRequired { providers } => {
                            let email_sent = if providers.contains(&1) && !providers.contains(&0) {
                                send_two_factor_email(&ep, &email, &hp, &device_id).is_ok()
                            } else {
                                false
                            };
                            Ok(VaultWorkerResult::TwoFactorNeeded {
                                server_url,
                                email,
                                providers,
                                email_sent,
                            })
                        }
                        LoginOutcome::NewDeviceVerificationRequired => {
                            Ok(VaultWorkerResult::NewDeviceNeeded { server_url, email })
                        }
                        LoginOutcome::Authenticated(resp) => {
                            let final_kdf = resp.kdf.unwrap_or(kdf);
                            let salt_str = resp.kdf_salt.as_deref().unwrap_or(&email);
                            let mk_for_unwrap = if final_kdf != kdf || resp.kdf_salt.is_some() {
                                derive_master_key(salt_str, &password, final_kdf)
                                    .map_err(|e| e.to_string())?
                            } else {
                                mk
                            };
                            let stretched =
                                stretch_master_key(&mk_for_unwrap).map_err(|e| e.to_string())?;
                            let sym_key =
                                decrypt_protected_symmetric_key(&resp.protected_key, &stretched)
                                    .map_err(|e| e.to_string())?;
                            let enc_sync = sync_raw(&ep, &resp.access_token).map_err(|e| e.to_string())?;
                            let items = decrypt_sync_ciphers(&enc_sync, &sym_key).map_err(|e| e.to_string())?;
                            let enroll_hello = want_hello && cached_hello.unwrap_or_else(is_hello_supported);
                            let hello_wrapped_key = if enroll_hello {
                                enroll_hello_tpm(&sym_key).ok()
                            } else {
                                None
                            };
                            let mut rec = SealedVaultRecord {
                                server_url,
                                email,
                                device_id,
                                kdf: final_kdf,
                                protected_key: resp.protected_key,
                                encrypted_sync_json: enc_sync,
                                hello_wrapped_key,
                                dpapi_refresh_token: None,
                                dpapi_api_client_id: None,
                                dpapi_api_client_secret: None,
                            };
                            if let Some(rt) = resp.refresh_token.as_ref() {
                                rec.set_refresh_token(rt);
                            }
                            if let Some(path) = SealedVaultRecord::default_path() {
                                let _ = rec.save_to_path(&path);
                            }
                            let meta = rec.meta();
                            drop(rec);
                            Ok(VaultWorkerResult::SetupDone {
                                meta,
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

    pub(in crate::host) fn spawn_vault_send_email_2fa(&mut self) {
        if self.vault_state.is_busy() {
            return;
        }
        let server_url = self.vault_state.server_input.trim().to_string();
        let email = self.vault_state.email_input.trim().to_string();
        let password = self.vault_state.master_pass_input.clone_secret();
        if email.is_empty() || password.is_empty() {
            let msg = "Escribe primero correo y contraseña maestra".to_string();
            self.vault_state.settings_status = msg.clone();
            self.vault_state.settings_is_error = true;
            if self.settings_win.is_some() {
                self.push_settings_update(msg);
            }
            return;
        }
        let device_id = match self.vault_state.pending_device_id.clone() {
            Some(id) => id,
            None => match generate_device_id() {
                Ok(id) => {
                    self.vault_state.pending_device_id = Some(id.clone());
                    id
                }
                Err(e) => {
                    let msg = e.to_string();
                    self.vault_state.settings_status = msg.clone();
                    self.vault_state.settings_is_error = true;
                    if self.settings_win.is_some() {
                        self.push_settings_update(msg);
                    }
                    return;
                }
            },
        };
        self.vault_state.pending_2fa_provider = 1;
        self.vault_state.show_master_pass = false;
        let hwnd_raw = self.hwnd.0 as isize;
        let (tx, rx) = mpsc::channel();
        self.vault_state.worker_rx = Some(rx);
        self.vault_state.settings_status = "Solicitando código 2FA por correo…".into();
        self.vault_state.settings_is_error = false;
        if self.settings_win.is_some() {
            self.push_settings_update(self.vault_state.settings_status.clone());
        }

        let _ = std::thread::Builder::new()
            .name("ailand-vault-2fa-mail".into())
            .stack_size(1024 * 1024)
            .spawn(move || {
                let res = (|| -> Result<VaultWorkerResult, String> {
                    let ep = ServerEndpoints::from_base_url(&server_url).map_err(|e| e.to_string())?;
                    let kdf = prelogin(&ep, &email).map_err(|e| e.to_string())?;
                    let kdf_tag = format_kdf_tag(kdf);
                    let mk = derive_master_key(&email, &password, kdf).map_err(|e| e.to_string())?;
                    let hp = derive_master_password_hash(&mk, &password).map_err(|e| e.to_string())?;
                    send_two_factor_email(&ep, &email, &hp, &device_id)
                        .map_err(|e| format!("{e} [{kdf_tag}]"))?;
                    Ok(VaultWorkerResult::Email2faSent)
                })();
                let msg = res.unwrap_or_else(|e| VaultWorkerResult::Failed {
                    msg: e,
                    fallback_to_password: false,
                });
                let _ = tx.send(msg);
                post_vault_msg(hwnd_raw);
            });
    }

    pub(in crate::host) fn spawn_vault_api_key_login(&mut self) {
        if self.vault_state.is_busy() {
            return;
        }
        let server_url = self.vault_state.server_input.trim().to_string();
        let email_hint = self.vault_state.email_input.trim().to_string();
        let client_id = self.vault_state.api_client_id_input.trim().to_string();
        let client_secret = self.vault_state.api_client_secret_input.clone_secret();
        let password = self.vault_state.master_pass_input.clone_secret();
        if client_id.is_empty() || client_secret.is_empty() || password.is_empty() {
            let msg = "Completa client_id, client_secret y contraseña maestra".to_string();
            self.vault_state.settings_status = msg.clone();
            self.vault_state.settings_is_error = true;
            if self.settings_win.is_some() {
                self.push_settings_update(msg);
            }
            return;
        }
        let want_hello = self.model.settings.vault_hello_enabled;
        let cached_hello = self.vault_state.hello_supported;
        let device_id = match self.vault_state.pending_device_id.clone() {
            Some(id) => id,
            None => match generate_device_id() {
                Ok(id) => {
                    self.vault_state.pending_device_id = Some(id.clone());
                    id
                }
                Err(e) => {
                    let msg = e.to_string();
                    self.vault_state.settings_status = msg.clone();
                    self.vault_state.settings_is_error = true;
                    if self.settings_win.is_some() {
                        self.push_settings_update(msg);
                    }
                    return;
                }
            },
        };
        self.vault_state.show_master_pass = false;
        let hwnd_raw = self.hwnd.0 as isize;
        let (tx, rx) = mpsc::channel();
        self.vault_state.worker_rx = Some(rx);
        self.vault_state.settings_status = "Autenticando con API Key…".into();
        self.vault_state.settings_is_error = false;
        if self.settings_win.is_some() {
            self.push_settings_update(self.vault_state.settings_status.clone());
        }

        let _ = std::thread::Builder::new()
            .name("ailand-vault-apikey".into())
            .stack_size(1024 * 1024)
            .spawn(move || {
                let res = (|| -> Result<VaultWorkerResult, String> {
                    let ep = ServerEndpoints::from_base_url(&server_url).map_err(|e| e.to_string())?;
                    let resp = login_with_api_key(&ep, &client_id, &client_secret, &device_id)
                        .map_err(|e| e.to_string())?;
                    let enc_sync = sync_raw(&ep, &resp.access_token).map_err(|e| e.to_string())?;
                    let profile = extract_sync_profile_info(&enc_sync);
                    let final_email = profile
                        .email
                        .filter(|e| !e.trim().is_empty())
                        .unwrap_or(email_hint);
                    if final_email.trim().is_empty() {
                        return Err("No se pudo obtener el correo del perfil — ingrésalo manualmente".into());
                    }
                    let final_protected_key = resp
                        .protected_key
                        .or(profile.protected_key)
                        .ok_or_else(|| "La respuesta no contiene la clave simétrica protegida".to_string())?;
                    let final_kdf = match resp.kdf.or(profile.kdf) {
                        Some(k) => k,
                        None => prelogin(&ep, &final_email).map_err(|e| e.to_string())?,
                    };
                    let salt_str = resp
                        .kdf_salt
                        .as_deref()
                        .or(profile.kdf_salt.as_deref())
                        .unwrap_or(&final_email);
                    let mk = derive_master_key(salt_str, &password, final_kdf)
                        .map_err(|e| e.to_string())?;
                    let stretched = stretch_master_key(&mk).map_err(|e| e.to_string())?;
                    let sym_key = decrypt_protected_symmetric_key(&final_protected_key, &stretched)
                        .map_err(|e| format!("API Key OK, fallo al descifrar bóveda: {e}"))?;
                    let items = decrypt_sync_ciphers(&enc_sync, &sym_key).map_err(|e| e.to_string())?;
                    let enroll_hello = want_hello && cached_hello.unwrap_or_else(is_hello_supported);
                    let hello_wrapped_key = if enroll_hello {
                        enroll_hello_tpm(&sym_key).ok()
                    } else {
                        None
                    };
                    let mut rec = SealedVaultRecord {
                        server_url,
                        email: final_email,
                        device_id,
                        kdf: final_kdf,
                        protected_key: final_protected_key,
                        encrypted_sync_json: enc_sync,
                        hello_wrapped_key,
                        dpapi_refresh_token: None,
                        dpapi_api_client_id: None,
                        dpapi_api_client_secret: None,
                    };
                    rec.set_api_credentials(&client_id, &client_secret);
                    if let Some(path) = SealedVaultRecord::default_path() {
                        let _ = rec.save_to_path(&path);
                    }
                    let meta = rec.meta();
                    drop(rec);
                    Ok(VaultWorkerResult::SetupDone {
                        meta,
                        session: VaultSession::new(sym_key, resp.access_token, items),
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

    pub(super) fn spawn_vault_unlock_password(&mut self) {
        if self.vault_state.is_busy() {
            return;
        }
        if self.vault_state.meta.is_none() {
            return;
        }
        let password = self.vault_state.master_pass_input.clone_secret();
        if password.is_empty() {
            if let Some(ref mut vm) = self.model.vault {
                vm.error_text = "Escribe tu contraseña maestra".into();
            }
            return;
        }
        let want_hello = self.model.settings.vault_hello_enabled;
        let cached_hello = self.vault_state.hello_supported;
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
                    let path = SealedVaultRecord::default_path()
                        .ok_or_else(|| "Ruta de bóveda no disponible".to_string())?;
                    let mut rec = SealedVaultRecord::load_from_path(&path)
                        .ok_or_else(|| "No se pudo leer vault.sealed".to_string())?;
                    let mk = derive_master_key(&rec.email, &password, rec.kdf).map_err(|e| e.to_string())?;
                    let stretched = stretch_master_key(&mk).map_err(|e| e.to_string())?;
                    let sym_key = decrypt_protected_symmetric_key(&rec.protected_key, &stretched)
                        .map_err(|_| "Contraseña maestra incorrecta".to_string())?;
                    let items = if rec.encrypted_sync_json.is_empty() {
                        Vec::new()
                    } else {
                        decrypt_sync_ciphers(&rec.encrypted_sync_json, &sym_key).map_err(|e| e.to_string())?
                    };
                    if want_hello
                        && rec.hello_wrapped_key.is_none()
                        && cached_hello.unwrap_or_else(is_hello_supported)
                    {
                        if let Ok(wrapped) = enroll_hello_tpm(&sym_key) {
                            rec.hello_wrapped_key = Some(wrapped);
                            let _ = rec.save_to_path(&path);
                        }
                    }
                    let meta = rec.meta();
                    drop(rec);
                    Ok(VaultWorkerResult::Unlocked {
                        session: VaultSession::new(sym_key, SecretString::empty(), items),
                        meta,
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
        if !self.vault_state.meta.as_ref().is_some_and(|m| m.hello_enrolled) {
            return;
        }
        // Strict <3 s explicit click gate before invoking TPM prompt.
        if !self.vault_state.hello_gate.consume_if_fresh(Instant::now()) {
            return;
        }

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
                    let path = SealedVaultRecord::default_path()
                        .ok_or_else(|| "Ruta de bóveda no disponible".to_string())?;
                    let rec = SealedVaultRecord::load_from_path(&path)
                        .ok_or_else(|| "No se pudo leer vault.sealed".to_string())?;
                    let wrapped = rec
                        .hello_wrapped_key
                        .as_ref()
                        .ok_or_else(|| "Windows Hello no está configurado".to_string())?;
                    let sym_key = unlock_hello_tpm(wrapped).map_err(|e| e.to_string())?;
                    let items = if rec.encrypted_sync_json.is_empty() {
                        Vec::new()
                    } else {
                        decrypt_sync_ciphers(&rec.encrypted_sync_json, &sym_key).map_err(|e| e.to_string())?
                    };
                    let meta = rec.meta();
                    drop(rec);
                    Ok(VaultWorkerResult::Unlocked {
                        session: VaultSession::new(sym_key, SecretString::empty(), items),
                        meta,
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

    pub(in crate::host) fn spawn_vault_sync(&mut self) {
        if self.vault_state.is_busy() {
            return;
        }
        if self.vault_state.meta.is_none() {
            return;
        }
        let Some(ref sess) = self.vault_state.session else {
            let msg = "Desbloquea primero la bóveda en la isla para sincronizar".to_string();
            self.vault_state.settings_status = msg.clone();
            self.vault_state.settings_is_error = true;
            if self.settings_win.is_some() {
                self.push_settings_update(msg);
            }
            return;
        };
        let sym_copy = sess.sym_key.clone_secret();
        let token = sess.access_token.clone_secret();
        let hwnd_raw = self.hwnd.0 as isize;
        let (tx, rx) = mpsc::channel();
        self.vault_state.worker_rx = Some(rx);
        self.vault_state.settings_status = "Sincronizando…".into();
        self.vault_state.settings_is_error = false;
        if let Some(ref mut vm) = self.model.vault {
            vm.busy = true;
            vm.status_hint = "Sincronizando…".into();
        }
        if self.settings_win.is_some() {
            self.push_settings_update(self.vault_state.settings_status.clone());
        }

        let _ = std::thread::Builder::new()
            .name("ailand-vault-sync".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let res = (|| -> Result<VaultWorkerResult, String> {
                    let path = SealedVaultRecord::default_path()
                        .ok_or_else(|| "Ruta de bóveda no disponible".to_string())?;
                    let mut rec = SealedVaultRecord::load_from_path(&path)
                        .ok_or_else(|| "No se pudo leer vault.sealed".to_string())?;
                    let refresh = rec.get_refresh_token();
                    let api_creds = rec.get_api_credentials();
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
                            if let Some(rt) = refresh.as_ref() {
                                let (at, nr) = refresh_access_token(&ep, rt).map_err(|e| e.to_string())?;
                                active_tok = at.clone_secret();
                                new_acc = Some(at);
                                new_ref = nr;
                                sync_raw(&ep, &active_tok).map_err(|e| e.to_string())?
                            } else if let Some((cid, csec)) = api_creds.as_ref() {
                                let resp = login_with_api_key(&ep, cid, csec, &rec.device_id)
                                    .map_err(|e| e.to_string())?;
                                active_tok = resp.access_token.clone_secret();
                                new_acc = Some(resp.access_token);
                                sync_raw(&ep, &active_tok).map_err(|e| e.to_string())?
                            } else {
                                return Err("Sesión expirada — reconecta tu cuenta".into());
                            }
                        }
                    };
                    let items = decrypt_sync_ciphers(&enc_sync, &sym_copy).map_err(|e| e.to_string())?;
                    rec.encrypted_sync_json = enc_sync;
                    if let Some(rt) = new_ref.as_ref() {
                        rec.set_refresh_token(rt);
                    }
                    let _ = rec.save_to_path(&path);
                    let meta = rec.meta();
                    drop(rec);
                    Ok(VaultWorkerResult::Synced {
                        meta,
                        new_access_token: new_acc,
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
        if self.vault_state.meta.is_none() {
            return;
        }
        let Some(ref sess) = self.vault_state.session else { return };
        if self.vault_state.edit_name.trim().is_empty() {
            if let Some(ref mut vm) = self.model.vault {
                vm.error_text = "Escribe un nombre para la entrada".into();
            }
            return;
        }
        let sym_copy = sess.sym_key.clone_secret();
        let token = sess.access_token.clone_secret();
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
                    let path = SealedVaultRecord::default_path()
                        .ok_or_else(|| "Ruta de bóveda no disponible".to_string())?;
                    let mut rec = SealedVaultRecord::load_from_path(&path)
                        .ok_or_else(|| "No se pudo leer vault.sealed".to_string())?;
                    let refresh = rec.get_refresh_token();
                    let api_creds = rec.get_api_credentials();
                    let ep = ServerEndpoints::from_base_url(&rec.server_url).map_err(|e| e.to_string())?;
                    let mut active_tok = token;
                    if active_tok.is_empty() {
                        if let Some(rt) = refresh.as_ref() {
                            let (at, _) = refresh_access_token(&ep, rt).map_err(|e| e.to_string())?;
                            active_tok = at;
                        } else if let Some((cid, csec)) = api_creds.as_ref() {
                            let resp = login_with_api_key(&ep, cid, csec, &rec.device_id)
                                .map_err(|e| e.to_string())?;
                            active_tok = resp.access_token;
                        } else {
                            return Err("Sesión expirada — sincroniza o reconecta".into());
                        }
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
                    rec.encrypted_sync_json = enc_sync;
                    let _ = rec.save_to_path(&path);
                    let meta = rec.meta();
                    drop(rec);
                    Ok(VaultWorkerResult::SavedCipher { meta, items, msg })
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
