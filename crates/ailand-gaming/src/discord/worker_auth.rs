//! Discord RPC connection, OAuth2 authorization, initial voice sync, and channel listing.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;

use ailand_core::{json_escape, DiscordStatus};
use windows::Win32::Foundation::HANDLE;

use super::events::{emit, handle_push_frame, push_voice, DiscordConfig, DiscordEvent, LiveVoice};
use super::ipc::{DiscordIpcClient, IpcError};
use super::oauth::{exchange_code_for_tokens, refresh_access_token, zeroize_string};
use super::{is_discord_ipc_available, launch_discord_minimized};

const VOICE_CHANNEL_EVENTS: &[&str] = &[
    "SPEAKING_START",
    "SPEAKING_STOP",
    "VOICE_STATE_CREATE",
    "VOICE_STATE_UPDATE",
    "VOICE_STATE_DELETE",
];

pub(super) fn subscribe_voice_channel(client: &mut DiscordIpcClient, cid: &str) {
    let arg = format!(r#"{{"channel_id":"{}"}}"#, json_escape(cid));
    for ev in VOICE_CHANNEL_EVENTS {
        let _ = client.subscribe(ev, &arg);
    }
}

pub(super) fn unsubscribe_voice_channel(client: &mut DiscordIpcClient, cid: &str) {
    let arg = format!(r#"{{"channel_id":"{}"}}"#, json_escape(cid));
    for ev in VOICE_CHANNEL_EVENTS {
        let _ = client.unsubscribe(ev, &arg);
    }
}

pub(super) fn handle_armed_frame(
    client: &mut Option<DiscordIpcClient>,
    voice: &mut LiveVoice,
    tx: &Sender<DiscordEvent>,
    hwnd_raw: isize,
    msg: u32,
) {
    let mut drop_client = false;
    let mut switched = false;
    if let Some(ref mut c) = client {
        match c.finish_armed_frame(2_000) {
            Ok(Some((_op, raw))) => {
                let res = handle_push_frame(&raw, voice);
                switched = res.voice_channel_switched;
                if res.changed && !switched {
                    push_voice(tx, hwnd_raw, msg, voice);
                }
            }
            Ok(None) => {}
            Err(_) => drop_client = true,
        }
    }
    if drop_client {
        *client = None;
        *voice = LiveVoice::default();
        push_voice(tx, hwnd_raw, msg, voice);
        emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
            status: DiscordStatus::DiscordClosed,
            discord_running: false,
            hint: "Discord se desconectó".into(),
        });
        return;
    }
    if switched {
        if let Some(ref mut c) = client {
            if let Some(old_cid) = voice.subscribed_channel_id.take() {
                unsubscribe_voice_channel(c, &old_cid);
            }
            if voice.in_call && !voice.channel_id.is_empty() {
                if let Ok(Some((cid, cname, parts))) = c.get_selected_voice_channel() {
                    voice.channel_id = cid;
                    voice.channel_name = cname;
                    voice.participants = parts;
                }
                let new_cid = voice.channel_id.clone();
                subscribe_voice_channel(c, &new_cid);
                voice.subscribed_channel_id = Some(new_cid);
            }
        }
        push_voice(tx, hwnd_raw, msg, voice);
    }
}

pub(super) fn ensure_client(
    cfg: &mut DiscordConfig,
    client: &mut Option<DiscordIpcClient>,
    voice: &mut LiveVoice,
    stop_ev: HANDLE,
    tx: &Sender<DiscordEvent>,
    hwnd_raw: isize,
    msg: u32,
) -> bool {
    if client.is_some() {
        return true;
    }
    match connect_and_auth(cfg, stop_ev, tx, hwnd_raw, msg) {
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
    stop_ev: HANDLE,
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
    let mut client = DiscordIpcClient::connect_with_stop(&cfg.client_id, Some(stop_ev)).map_err(|e| match e {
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
                        | IpcError::Cancelled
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
        let old_sub = voice.subscribed_channel_id.take();
        match sel {
            Some((cid, cname, parts)) => {
                if let Some(old) = old_sub.filter(|o| o != &cid) {
                    unsubscribe_voice_channel(client, &old);
                }
                voice.in_call = true;
                voice.channel_id = cid.clone();
                voice.channel_name = cname;
                voice.participants = parts;
                subscribe_voice_channel(client, &cid);
                voice.subscribed_channel_id = Some(cid);
            }
            None => {
                if let Some(old) = old_sub {
                    unsubscribe_voice_channel(client, &old);
                }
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

pub(super) struct DiscordSink<'a> {
    pub tx: &'a Sender<DiscordEvent>,
    pub hwnd_raw: isize,
    pub msg: u32,
}

pub(super) fn fetch_channels_if_needed(
    client: &mut DiscordIpcClient,
    sink: DiscordSink<'_>,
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
            emit(sink.tx, sink.hwnd_raw, sink.msg, DiscordEvent::ChannelsLoaded(chans));
        }
    }
}

pub(super) fn handle_authorize_cmd(
    cfg: &mut DiscordConfig,
    client: &mut Option<DiscordIpcClient>,
    voice: &mut LiveVoice,
    stop_ev: HANDLE,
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
    let Ok(mut c) = DiscordIpcClient::connect_with_stop(&cfg.client_id, Some(stop_ev)) else {
        return;
    };
    let mut code = match c.authorize(&cfg.client_id) {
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
    let res = exchange_code_for_tokens(&cfg.client_id, &cfg.client_secret, &code);
    zeroize_string(&mut code);
    match res {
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
