//! Discord RPC connection, OAuth2 authorization, initial voice sync, and channel listing.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;

use ailand_core::DiscordStatus;

use super::events::{emit, push_voice, DiscordConfig, DiscordEvent, LiveVoice};
use super::ipc::{DiscordIpcClient, IpcError};
use super::oauth::{exchange_code_for_tokens, refresh_access_token};
use super::{is_discord_ipc_available, launch_discord_minimized};

pub(super) fn ensure_client(
    cfg: &mut DiscordConfig,
    client: &mut Option<DiscordIpcClient>,
    voice: &mut LiveVoice,
    tx: &Sender<DiscordEvent>,
    hwnd_raw: isize,
    msg: u32,
) -> bool {
    if client.is_some() {
        return true;
    }
    match connect_and_auth(cfg, tx, hwnd_raw, msg) {
        Ok(mut c) => {
            sync_initial_state(&mut c, voice, tx, hwnd_raw, msg);
            emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                status: DiscordStatus::Connected,
                discord_running: true,
                hint: "Conectado".into(),
            });
            *client = Some(c);
            true
        }
        Err(st) => {
            emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                discord_running: st != DiscordStatus::DiscordClosed,
                hint: match &st {
                    DiscordStatus::DiscordClosed => "Discord está cerrado".into(),
                    DiscordStatus::NeedsAuth => "Autoriza Discord RPC en Integraciones".into(),
                    DiscordStatus::Error(e) => e.clone(),
                    _ => "No conectado".into(),
                },
                status: st,
            });
            false
        }
    }
}

pub(super) fn connect_and_auth(
    cfg: &mut DiscordConfig,
    tx: &Sender<DiscordEvent>,
    hwnd_raw: isize,
    msg: u32,
) -> Result<DiscordIpcClient, DiscordStatus> {
    if !is_discord_ipc_available() {
        return Err(DiscordStatus::DiscordClosed);
    }
    if cfg.client_id.trim().is_empty() {
        return Err(DiscordStatus::NeedsAuth);
    }
    let mut client = DiscordIpcClient::connect(&cfg.client_id).map_err(|e| match e {
        IpcError::NotRunning => DiscordStatus::DiscordClosed,
        other => DiscordStatus::Error(other.message()),
    })?;
    if !cfg.access_token.trim().is_empty() {
        match client.authenticate(&cfg.access_token) {
            Ok(()) => return Ok(client),
            Err(IpcError::AuthRequired(_)) => {}
            Err(e) => return Err(DiscordStatus::Error(e.message())),
        }
    }
    if !cfg.refresh_token.trim().is_empty() && !cfg.client_secret.trim().is_empty() {
        match refresh_access_token(&cfg.client_id, &cfg.client_secret, &cfg.refresh_token) {
            Ok(toks) => {
                cfg.access_token = toks.access_token.clone();
                if !toks.refresh_token.is_empty() {
                    cfg.refresh_token = toks.refresh_token.clone();
                }
                emit(tx, hwnd_raw, msg, DiscordEvent::TokensUpdated(toks));
                match client.authenticate(&cfg.access_token) {
                    Ok(()) => return Ok(client),
                    Err(
                        e @ (IpcError::TransientStartup(_)
                        | IpcError::Timeout
                        | IpcError::Closed),
                    ) => return Err(DiscordStatus::Error(e.message())),
                    Err(_) => {}
                }
            }
            Err(err) => {
                if !err.contains("HTTP 400") && !err.contains("HTTP 401") {
                    return Err(DiscordStatus::Error(err));
                }
            }
        }
    }
    Err(DiscordStatus::NeedsAuth)
}

pub(super) fn sync_initial_state(
    client: &mut DiscordIpcClient,
    voice: &mut LiveVoice,
    tx: &Sender<DiscordEvent>,
    hwnd_raw: isize,
    msg: u32,
) {
    if let Ok((m, d)) = client.get_voice_settings() {
        voice.muted = m;
        voice.deaf = d;
    }
    if let Ok(sel) = client.get_selected_voice_channel() {
        match sel {
            Some((cid, cname, parts)) => {
                voice.in_call = true;
                voice.channel_id = cid.clone();
                voice.channel_name = cname;
                voice.participants = parts;
                let arg = format!(r#"{{"channel_id":"{cid}"}}"#);
                for ev in ["SPEAKING_START", "SPEAKING_STOP", "VOICE_STATE_UPDATE"] {
                    let _ = client.subscribe(ev, &arg);
                }
            }
            None => {
                voice.in_call = false;
                voice.channel_id.clear();
                voice.channel_name.clear();
                voice.participants.clear();
            }
        }
    }
    let _ = client.subscribe("VOICE_SETTINGS_UPDATE", "{}");
    let _ = client.subscribe("VOICE_CHANNEL_SELECT", "{}");
    push_voice(tx, hwnd_raw, msg, voice);
}

pub(super) fn fetch_channels_if_needed(
    client: &mut DiscordIpcClient,
    tx: &Sender<DiscordEvent>,
    hwnd_raw: isize,
    msg: u32,
    loaded: &mut bool,
    force: bool,
    preferred_guild_id: Option<&str>,
    abort: &AtomicBool,
) {
    if (!force && *loaded) || abort.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Ok(chans) = client.load_voice_channels(24, preferred_guild_id, abort) {
        if !chans.is_empty() || !abort.load(std::sync::atomic::Ordering::Relaxed) {
            *loaded = true;
            emit(tx, hwnd_raw, msg, DiscordEvent::ChannelsLoaded(chans));
        }
    }
}

pub(super) fn handle_authorize_cmd(
    cfg: &mut DiscordConfig,
    client: &mut Option<DiscordIpcClient>,
    voice: &mut LiveVoice,
    tx: &Sender<DiscordEvent>,
    hwnd_raw: isize,
    msg: u32,
) {
    if !is_discord_ipc_available() {
        let _ = launch_discord_minimized();
        emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
            status: DiscordStatus::DiscordClosed,
            discord_running: false,
            hint: "Abriendo Discord… vuelve a pulsar Autorizar".into(),
        });
        return;
    }
    if cfg.client_id.trim().is_empty() || cfg.client_secret.trim().is_empty() {
        emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
            status: DiscordStatus::NeedsAuth,
            discord_running: true,
            hint: "Configura Client ID y Secret en Integraciones".into(),
        });
        return;
    }
    let Ok(mut c) = DiscordIpcClient::connect(&cfg.client_id) else {
        return;
    };
    let code = match c.authorize(&cfg.client_id) {
        Ok(code) => code,
        Err(e) => {
            emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                status: DiscordStatus::Error(e.message()),
                discord_running: true,
                hint: "Autorización cancelada".into(),
            });
            return;
        }
    };
    match exchange_code_for_tokens(&cfg.client_id, &cfg.client_secret, &code) {
        Ok(toks) => {
            cfg.access_token = toks.access_token.clone();
            cfg.refresh_token = toks.refresh_token.clone();
            emit(tx, hwnd_raw, msg, DiscordEvent::TokensUpdated(toks));
            if c.authenticate(&cfg.access_token).is_ok() {
                sync_initial_state(&mut c, voice, tx, hwnd_raw, msg);
                emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                    status: DiscordStatus::Connected,
                    discord_running: true,
                    hint: "Autorizado y conectado".into(),
                });
                *client = Some(c);
            }
        }
        Err(e) => emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
            status: DiscordStatus::Error(e),
            discord_running: true,
            hint: "Error intercambiando token OAuth2".into(),
        }),
    }
}
