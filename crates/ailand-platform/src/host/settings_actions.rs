//! Settings action dispatcher honoring module gating, cache freeing, and app launch animations.

use ailand_core::imap_preset_next;
use ailand_gaming::{capture_current_profile, launch_or_focus_playnite, save_profiles};
use ailand_productivity::{ClipboardService, ShelfPasteData};
use ailand_render::SettingsAction;
use ailand_storage::unix_now_sec;

use super::quick_ask_ctl::SECRET_GEMINI_KEY;
use super::services_ctl::SECRET_IMAP_PASS;
use super::AppState;

impl AppState {
    pub(super) fn handle_settings_action(&mut self, act: SettingsAction) {
        let mut status = String::new();
        let mut persist = true;
        match act {
            SettingsAction::SetTheme(theme) => {
                self.model.settings.theme = theme;
                self.model.theme = theme;
                self.sync_oled_timer();
            }
            SettingsAction::ToggleShowLyrics => {
                self.model.settings.show_lyrics = !self.model.settings.show_lyrics;
                self.model.last_compact_text.clear();
                self.sync_compact_media_width();
            }
            SettingsAction::ToggleAudioWaves => {
                self.model.settings.audio_reactive_waves = !self.model.settings.audio_reactive_waves;
                self.sync_media_visualizer_state();
                self.sync_media_timer();
            }
            SettingsAction::CycleAuraIntensity => self.model.settings.cycle_aura_intensity(),
            SettingsAction::ToggleHoverOpen => {
                self.model.settings.hover_to_open = !self.model.settings.hover_to_open;
            }
            SettingsAction::ToggleAutoClose => {
                self.model.settings.auto_close_on_leave = !self.model.settings.auto_close_on_leave;
            }
            SettingsAction::ToggleSmartBrowserPeek => {
                self.model.settings.smart_browser_peek = !self.model.settings.smart_browser_peek;
                self.sync_foreground_tracker();
                if !self.model.settings.smart_browser_peek {
                    self.model.smart_peek_active = false;
                    self.on_game_state_changed();
                }
            }
            SettingsAction::ToggleOledCare => {
                self.model.settings.oled_care = !self.model.settings.oled_care;
                self.sync_oled_timer();
            }
            SettingsAction::ToggleGameHide => {
                self.model.settings.game_mode_hide_island = !self.model.settings.game_mode_hide_island;
                if !self.model.settings.game_mode_hide_island && self.model.in_game_hidden {
                    self.restore_island_from_game();
                }
            }
            SettingsAction::ToggleAppLaunchAnimations => {
                self.model.settings.app_launch_animations = !self.model.settings.app_launch_animations;
                self.sync_app_launch_hook();
            }
            SettingsAction::ToggleHaptics => {
                self.model.settings.gamepad_haptics = !self.model.settings.gamepad_haptics;
            }
            SettingsAction::CycleClipTexts => {
                self.model.settings.clipboard_max_texts = match self.model.settings.clipboard_max_texts {
                    0..=19 => 30, 20..=44 => 60, 45..=89 => 120, _ => 15,
                };
            }
            SettingsAction::CycleClipImages => {
                self.model.settings.clipboard_max_images = match self.model.settings.clipboard_max_images {
                    0..=7 => 10, 8..=14 => 20, 15..=29 => 40, _ => 5,
                };
            }
            SettingsAction::ToggleModClipboard => {
                self.model.settings.mod_clipboard = !self.model.settings.mod_clipboard;
                if !self.model.settings.mod_clipboard {
                    self.model.clipboard_items.clear();
                    self.model.clipboard_items.shrink_to_fit();
                    self.model.recent_clip = None;
                    if self.model.active_tab == ailand_core::HubTab::Clipboard {
                        self.model.active_tab = ailand_core::HubTab::Home;
                    }
                }
                self.sync_productivity_hooks();
            }
            SettingsAction::ToggleModShelf => {
                self.model.settings.mod_shelf = !self.model.settings.mod_shelf;
                if !self.model.settings.mod_shelf {
                    self.model.shelf_items.clear();
                    self.model.shelf_items.shrink_to_fit();
                    if self.model.active_tab == ailand_core::HubTab::Shelf {
                        self.model.active_tab = ailand_core::HubTab::Home;
                    }
                }
                self.sync_productivity_hooks();
                self.sync_download_monitor();
            }
            SettingsAction::ToggleModWeather => {
                self.model.settings.mod_weather = !self.model.settings.mod_weather;
                if !self.model.settings.mod_weather {
                    self.model.weather = None;
                    if self.model.active_tab == ailand_core::HubTab::Weather {
                        self.model.active_tab = ailand_core::HubTab::Home;
                    }
                }
            }
            SettingsAction::ToggleModGaming => {
                self.model.settings.mod_gaming = !self.model.settings.mod_gaming;
                if self.model.settings.mod_gaming {
                    self.start_gaming_monitors();
                } else {
                    self.stop_gaming_monitors();
                }
            }
            SettingsAction::ToggleModVault => {
                self.model.settings.mod_vault = !self.model.settings.mod_vault;
                if !self.model.settings.mod_vault {
                    self.lock_vault(None);
                    if self.model.active_tab == ailand_core::HubTab::Vault {
                        self.model.active_tab = ailand_core::HubTab::Home;
                    }
                }
                status = if self.model.settings.mod_vault {
                    "Bóveda Bitwarden / Vaultwarden activada (0 MB en reposo)".into()
                } else {
                    "Bóveda desactivada y memoria limpiada".into()
                };
            }
            SettingsAction::CycleVaultAutolock => {
                self.model.settings.vault_autolock_mins = match self.model.settings.vault_autolock_mins {
                    0..=2 => 5,
                    3..=7 => 15,
                    8..=20 => 30,
                    _ => 1,
                };
                self.sync_vault_timers();
                status = format!("Auto-bloqueo Vault: {} min", self.model.settings.vault_autolock_mins);
            }
            SettingsAction::CycleVaultServerPreset => {
                persist = false;
                let low = self.vault_state.server_input.trim().to_ascii_lowercase();
                self.vault_state.server_input = if low.contains("bitwarden.com") || low.is_empty() {
                    String::from("https://vault.bitwarden.eu")
                } else {
                    String::from("https://vault.bitwarden.com")
                };
                status = format!("Servidor Bitwarden: {}", self.vault_state.server_input);
            }
            SettingsAction::ToggleVaultShowPassword => {
                persist = false;
                self.vault_state.show_master_pass = !self.vault_state.show_master_pass;
                status = if self.vault_state.show_master_pass {
                    "Mostrando clave maestra mientras editas".into()
                } else {
                    "Clave maestra oculta".into()
                };
            }
            SettingsAction::VaultConnect => {
                persist = false;
                if self.vault_state.meta.is_some() {
                    self.spawn_vault_sync();
                    status = self.vault_state.settings_status.clone();
                } else {
                    self.spawn_vault_setup_login();
                    status = self.vault_state.settings_status.clone();
                }
            }
            SettingsAction::VaultSendEmail2fa => {
                persist = false;
                self.spawn_vault_send_email_2fa();
                status = self.vault_state.settings_status.clone();
            }
            SettingsAction::VaultConnectApiKey => {
                persist = false;
                self.spawn_vault_api_key_login();
                status = self.vault_state.settings_status.clone();
            }
            SettingsAction::VaultSyncNow => {
                persist = false;
                self.spawn_vault_sync();
                status = self.vault_state.settings_status.clone();
            }
            SettingsAction::VaultDisconnect => {
                persist = false;
                self.sign_out_vault();
                status = "Cuenta Bitwarden desvinculada".into();
            }
            SettingsAction::ToggleModOtp => {
                self.model.settings.mod_otp = !self.model.settings.mod_otp;
                self.sync_notification_service();
                self.sync_imap_watcher();
            }
            SettingsAction::ToggleOtpWindowsNotifications => {
                self.model.settings.otp_windows_notifications =
                    !self.model.settings.otp_windows_notifications;
                self.sync_notification_service();
                status = if self.model.settings.otp_windows_notifications {
                    "OTP escuchará notificaciones de Windows".into()
                } else {
                    "OTP solo por correo IMAP (sin hilos de notificaciones Win)".into()
                };
            }
            SettingsAction::ToggleSmoothAutoLite => {
                self.model.settings.smooth_auto_lite = !self.model.settings.smooth_auto_lite;
                self.sync_smooth_bridge_service();
                status = if self.model.settings.smooth_auto_lite {
                    "Modo ligero automático con Smooth activado".into()
                } else {
                    "Modo ligero automático con Smooth desactivado".into()
                };
            }
            SettingsAction::ToggleBatteryAlerts => {
                self.model.settings.battery_alerts = !self.model.settings.battery_alerts;
                self.sync_battery_monitor();
                status = if self.model.settings.battery_alerts {
                    "Alertas de batería (Mandos + BT) activadas".into()
                } else {
                    "Alertas de batería desactivadas (0 hilos BT)".into()
                };
            }
            SettingsAction::ToggleOtpAllowAnyApp => {
                self.model.settings.otp_allow_any_app = !self.model.settings.otp_allow_any_app;
                status = if self.model.settings.otp_allow_any_app {
                    "OTP acepta notificaciones de cualquier app".into()
                } else {
                    "OTP restringido a lista permitida".into()
                };
            }
            SettingsAction::RecheckNotifPermission => {
                persist = false;
                self.model.settings.mod_notifications = true;
                self.notif_service = None;
                self.sync_notification_service();
                status = "Reverificando permiso WinRT de notificaciones…".into();
            }
            SettingsAction::ToggleImapEnabled => {
                self.model.settings.imap_enabled = !self.model.settings.imap_enabled;
                self.sync_imap_watcher();
                status = self.otp_diag.imap_status.clone();
            }
            SettingsAction::CycleImapProvider => {
                let (pid, lbl, def_host, def_port) = imap_preset_next(&self.model.settings.imap_provider);
                self.model.settings.imap_provider = pid.into();
                if !def_host.is_empty() {
                    self.model.settings.imap_host = def_host.into();
                }
                self.model.settings.imap_port = def_port;
                self.sync_imap_watcher();
                status = format!("Proveedor IMAP: {lbl}");
            }
            SettingsAction::TestImapConnection => {
                persist = false;
                self.spawn_imap_test();
                status = "Probando conexión IMAP TLS…".into();
            }
            SettingsAction::ClearImapPassword => {
                persist = false;
                if let Some(db) = self.ensure_storage() {
                    db.delete_secret(SECRET_IMAP_PASS);
                }
                self.sync_imap_watcher();
                status = "Contraseña IMAP eliminada".into();
            }
            SettingsAction::ToggleModDiscord => {
                self.model.settings.mod_discord = !self.model.settings.mod_discord;
                if !self.model.settings.mod_discord {
                    self.stop_discord_service();
                    if self.model.active_tab == ailand_core::HubTab::Discord {
                        self.model.active_tab = ailand_core::HubTab::Home;
                    }
                    if self.model.gamebar.active_tab == ailand_core::GameBarTab::Discord {
                        self.model.gamebar.active_tab = ailand_core::GameBarTab::Utilities;
                    }
                }
                self.model.gamebar.mod_discord_enabled = self.model.settings.mod_discord;
                status = if self.model.settings.mod_discord {
                    "Pestaña Discord activada (lazy, 0 MB en reposo)".into()
                } else {
                    "Discord desactivado".into()
                };
            }
            SettingsAction::AuthorizeDiscord => {
                persist = false;
                if !self.model.settings.mod_discord {
                    self.model.settings.mod_discord = true;
                    self.persist_settings();
                }
                self.handle_discord_hub_action(ailand_core::ExpandedAction::DiscordAuthorize);
                status = "Iniciando autorización Discord RPC…".into();
            }
            SettingsAction::ToggleModNotifications => {
                self.model.settings.mod_notifications = !self.model.settings.mod_notifications;
                self.sync_notification_service();
                status = if self.model.settings.mod_notifications {
                    "Iniciando escucha WinRT de notificaciones…".into()
                } else {
                    "Notificaciones WinRT desactivadas (0 MB)".into()
                };
            }
            SettingsAction::ToggleHdrAll => {
                persist = false;
                self.spawn_hdr_toggle();
                status = "Alternando HDR…".into();
            }
            SettingsAction::CycleIslandMonitor => {
                let count = crate::monitor::enumerate_monitors().len() as i32;
                let cur = self.model.settings.monitor_index;
                let next = if cur < 0 {
                    0
                } else if cur + 1 < count {
                    cur + 1
                } else {
                    -1
                };
                self.model.settings.monitor_index = next;
                self.model.settings.x_offset_dip = 0;
                self.x_offset_dip = 0.0;
                let (_idx, met) = crate::monitor::monitor_for_index(next);
                self.screen = met.screen;
                self.dpi = met.dpi;
                self.scale = met.scale;
                if let Some(ref handle) = self.dnd_handle {
                    handle.set_dpi(self.scale);
                }
                self.force_stage_geometry(self.stage_mode);
                status = self.island_monitor_label();
            }
            SettingsAction::RecenterIsland => {
                persist = false;
                self.recenter_island();
                status = "Isla centrada".into();
            }
            SettingsAction::CaptureProfile => {
                let n = self.profiles.len() + 1;
                let id = format!("profile_{}", unix_now_sec());
                let name = format!("Perfil {n}");
                self.profiles.push(capture_current_profile(&id, &name));
                if let Some(db) = self.ensure_storage() {
                    save_profiles(&db, &self.profiles);
                }
                status = format!("Guardado «{name}»");
            }
            SettingsAction::ApplyProfile(idx) => {
                persist = false;
                if let Some(p) = self.profiles.get(idx).cloned() {
                    let is_tv = !self.model.settings.tv_profile_id.is_empty()
                        && p.id == self.model.settings.tv_profile_id;
                    status = format!("Aplicando «{}»…", p.name);
                    self.spawn_apply_profile(p, Some(is_tv));
                }
            }
            SettingsAction::SetTvProfile(idx) => {
                if let Some(p) = self.profiles.get(idx) {
                    self.model.settings.tv_profile_id = p.id.clone();
                    status = format!("«{}» marcado como TV", p.name);
                }
            }
            SettingsAction::SetDesktopProfile(idx) => {
                if let Some(p) = self.profiles.get(idx) {
                    self.model.settings.desktop_profile_id = p.id.clone();
                    status = format!("«{}» marcado como Escritorio", p.name);
                }
            }
            SettingsAction::DeleteProfile(idx) => {
                if idx < self.profiles.len() {
                    let removed = self.profiles.remove(idx);
                    if self.model.settings.tv_profile_id == removed.id {
                        self.model.settings.tv_profile_id.clear();
                    }
                    if self.model.settings.desktop_profile_id == removed.id {
                        self.model.settings.desktop_profile_id.clear();
                    }
                    if let Some(db) = self.ensure_storage() {
                        save_profiles(&db, &self.profiles);
                    }
                    status = format!("Eliminado «{}»", removed.name);
                }
            }
            SettingsAction::LaunchOrDetectPlaynite => {
                persist = false;
                status = launch_or_focus_playnite(&self.model.settings.playnite_path).1;
            }
            SettingsAction::TestOtpCopy => {
                persist = false;
                self.trigger_demo_otp_banner();
                status = "Banner OTP demo mostrado (pulsa [Pegar] en la isla)".into();
            }
            SettingsAction::PasteGeminiKey => {
                persist = false;
                match ClipboardService::read_clipboard_for_shelf(self.hwnd) {
                    Some(ShelfPasteData::Text(raw)) => {
                        let key = raw.trim();
                        if key.len() < 12 {
                            status = "El texto copiado no parece una Gemini API Key".into();
                        } else if let Some(db) = self.ensure_storage() {
                            status = if db.set_secret(SECRET_GEMINI_KEY, key) {
                                "Gemini API Key cifrada con DPAPI y guardada".into()
                            } else {
                                "Error DPAPI al cifrar la clave".into()
                            };
                        }
                    }
                    _ => status = "Copia primero tu Gemini API Key al portapapeles".into(),
                }
            }
            SettingsAction::ClearGeminiKey => {
                persist = false;
                if let Some(db) = self.ensure_storage() {
                    db.delete_secret(SECRET_GEMINI_KEY);
                }
                status = "Gemini API Key eliminada".into();
            }
            SettingsAction::SetHotkey(hk_act, binding) => {
                let res = self.model.settings.hotkeys.set(hk_act, binding);
                if let Some(err) = res.error_message() {
                    persist = false;
                    status = err;
                } else {
                    self.register_hotkeys();
                    status = self
                        .hotkey_statuses
                        .iter()
                        .find(|(a, _, _)| *a == hk_act)
                        .map(|(_, ok, msg)| {
                            if *ok { format!("Atajo «{}» guardado", hk_act.label()) } else { msg.clone() }
                        })
                        .unwrap_or_else(|| "Atajo actualizado".into());
                }
            }
            SettingsAction::ClearHotkey(hk_act) => {
                self.model.settings.hotkeys.set(hk_act, ailand_core::HotkeyBinding::empty());
                self.register_hotkeys();
                status = format!("Atajo «{}» desactivado", hk_act.label());
            }
            SettingsAction::ResetHotkeys => {
                self.model.settings.hotkeys.reset_defaults();
                self.register_hotkeys();
                status = "Atajos restaurados a valores predeterminados".into();
            }
            SettingsAction::ToggleStartWithWindows => {
                persist = false;
                let next = !crate::services::is_startup_enabled();
                status = match crate::services::set_startup_enabled(next) {
                    Ok(()) if next => "Inicio con Windows activado".into(),
                    Ok(()) => "Inicio con Windows desactivado".into(),
                    Err(e) => e,
                };
            }
            SettingsAction::ToggleEcoMode => {
                self.model.settings.eco_mode = !self.model.settings.eco_mode;
                self.sync_eco_mode_effects();
                status = if self.model.settings.eco_mode {
                    "Modo Ahorro / Eco activado".into()
                } else if self.model.system_battery_saver {
                    "Eco manual desactivado (sigue activo por Ahorro de batería Windows)".into()
                } else {
                    "Modo Ahorro / Eco desactivado".into()
                };
            }
            SettingsAction::CheckUpdates => {
                persist = false;
                self.spawn_check_updates();
                status = "Buscando actualizaciones en GitHub Releases…".into();
            }
            SettingsAction::InstallUpdate => {
                persist = false;
                self.spawn_install_pending_update();
                status = self.updater_state.status_hint.clone();
            }
            SettingsAction::Close
            | SettingsAction::Minimize
            | SettingsAction::SelectSection(_)
            | SettingsAction::StartCaptureHotkey(_)
            | SettingsAction::FocusTextField(_) => {
                persist = false;
            }
        }
        if persist {
            self.persist_settings();
        }
        self.push_settings_update(status);
        if !self.model.in_game_hidden {
            self.refresh_telemetry();
            self.render_now(true);
        }
    }
}
