//! Discord RPC launch/join/close lifecycle orchestration (fast minimized launch + retries).
//! Auth, initial sync, and channel loading live in `worker_auth.rs`.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use ailand_core::DiscordStatus;
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::WaitForSingleObject;

use super::events::{emit, push_voice, DiscordConfig, DiscordEvent, LiveVoice};
use super::ipc::{DiscordIpcClient, IpcError};
use super::worker_auth::{
    connect_and_auth, ensure_client, fetch_channels_if_needed, sync_initial_state, DiscordSink,
};
use super::{
    close_discord_cleanly, find_discord_pids, is_discord_ipc_available, launch_discord_minimized,
    minimize_discord_windows, resolve_discord_invite,
};

pub(super) fn wait_cancelable(stop_ev: HANDLE, ms: u32) -> bool {
    unsafe { WaitForSingleObject(stop_ev, ms) == WAIT_OBJECT_0 }
}

/// Launches Discord minimized (fast direct `app-*` exe), waits for IPC pipe + RPC settle,
/// connects, authenticates with transient retries, resolves invite URLs if needed, and joins.
#[allow(clippy::too_many_arguments)]
pub(super) fn do_launch_and_join(
    cfg: &mut DiscordConfig,
    client: &mut Option<DiscordIpcClient>,
    voice: &mut LiveVoice,
    stop_ev: HANDLE,
    mut chan_opt: Option<String>,
    invite_url: Option<String>,
    connect_only: bool,
    channels_loaded: &mut bool,
    urgent_abort: &AtomicBool,
    tx: &Sender<DiscordEvent>,
    hwnd_raw: isize,
    msg: u32,
) {
    let mut preferred_guild: Option<(String, String)> = None;
    if chan_opt.is_none() {
        if let Some(url) = invite_url.as_deref() {
            emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                status: DiscordStatus::Connecting,
                discord_running: is_discord_ipc_available(),
                hint: "Resolviendo invitación Discord…".into(),
            });
            if let Some(inv) = resolve_discord_invite(url) {
                if let Some(vc_id) = inv.voice_channel_id {
                    emit(tx, hwnd_raw, msg, DiscordEvent::AutoSelectedTarget {
                        guild_name: inv.guild_name.clone(),
                        channel_id: vc_id.clone(),
                        channel_name: inv.voice_channel_name.unwrap_or_else(|| "Voz".into()),
                    });
                    chan_opt = Some(vc_id);
                } else {
                    preferred_guild = Some((inv.guild_id, inv.guild_name));
                }
            }
        }
    }

    if !connect_only && chan_opt.is_none() && preferred_guild.is_none() {
        emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
            status: if client.is_some() {
                DiscordStatus::Connected
            } else if is_discord_ipc_available() {
                DiscordStatus::Disconnected
            } else {
                DiscordStatus::DiscordClosed
            },
            discord_running: is_discord_ipc_available(),
            hint: "Elige un canal de voz en la pestaña Discord".into(),
        });
        return;
    }

    let mut just_launched = false;
    if !is_discord_ipc_available() {
        just_launched = true;
        emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
            status: DiscordStatus::Connecting,
            discord_running: false,
            hint: "Abriendo Discord…".into(),
        });
        if find_discord_pids().is_empty() && !launch_discord_minimized() {
            emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                status: DiscordStatus::DiscordClosed,
                discord_running: false,
                hint: "No se pudo abrir Discord".into(),
            });
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(45);
        let mut ticks = 0u32;
        while !is_discord_ipc_available() {
            if wait_cancelable(stop_ev, 200) { return; }
            ticks = ticks.wrapping_add(1);
            if ticks.is_multiple_of(8) {
                let _ = minimize_discord_windows();
            }
            if Instant::now() >= deadline {
                emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                    status: DiscordStatus::DiscordClosed,
                    discord_running: false,
                    hint: "Discord tardó demasiado en iniciar".into(),
                });
                return;
            }
        }
        let _ = minimize_discord_windows();
        // Give Discord's local RPC server ~800 ms after pipe creation before handshake/auth.
        if wait_cancelable(stop_ev, 800) { return; }
    }

    if client.is_none() {
        let tries = if just_launched { 20 } else { 4 };
        let mut last_st = DiscordStatus::DiscordClosed;
        for i in 0..tries {
            match connect_and_auth(cfg, stop_ev, tx, hwnd_raw, msg) {
                Ok(c) => {
                    *client = Some(c);
                    break;
                }
                Err(DiscordStatus::NeedsAuth) => {
                    emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                        status: DiscordStatus::NeedsAuth,
                        discord_running: true,
                        hint: "Autoriza Discord RPC en Integraciones".into(),
                    });
                    return;
                }
                Err(st) => {
                    last_st = st;
                    if just_launched && i % 3 == 2 {
                        let _ = minimize_discord_windows();
                    }
                    if i + 1 < tries && wait_cancelable(stop_ev, 750) { return; }
                }
            }
        }
        if client.is_none() {
            emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                discord_running: is_discord_ipc_available(),
                hint: match &last_st {
                    DiscordStatus::Error(e) => e.clone(),
                    _ => "No se pudo conectar con Discord".into(),
                },
                status: last_st,
            });
            return;
        }
    }

    if chan_opt.is_none() {
        if let Some((ref gid, ref gname)) = preferred_guild {
            if let Some(c) = client.as_mut() {
                if let Ok(chans) = c.load_voice_channels(24, Some(gid), urgent_abort) {
                    if !chans.is_empty() {
                        *channels_loaded = true;
                        let picked = chans.iter().find(|ch| ch.guild_id == *gid).cloned();
                        emit(tx, hwnd_raw, msg, DiscordEvent::ChannelsLoaded(chans));
                        if let Some(picked) = picked {
                            emit(tx, hwnd_raw, msg, DiscordEvent::AutoSelectedTarget {
                                guild_name: if picked.guild_name.is_empty() {
                                    gname.clone()
                                } else {
                                    picked.guild_name.clone()
                                },
                                channel_id: picked.channel_id.clone(),
                                channel_name: picked.channel_name.clone(),
                            });
                            chan_opt = Some(picked.channel_id);
                        }
                    }
                }
            }
            if !connect_only && chan_opt.is_none() {
                emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                    status: DiscordStatus::Connected,
                    discord_running: is_discord_ipc_available(),
                    hint: format!("No se halló canal de voz en {gname}"),
                });
                return;
            }
        }
    }

    if let Some(cid) = chan_opt {
        let mut ok = false;
        let mut last_err = String::new();
        let tries = if just_launched { 12 } else { 3 };
        for i in 0..tries {
            if client.is_none() && !ensure_client(cfg, client, voice, stop_ev, tx, hwnd_raw, msg) {
                if i + 1 < tries && wait_cancelable(stop_ev, 500) { return; }
                continue;
            }
            match client.as_mut().unwrap().select_voice_channel(Some(&cid)) {
                Ok(()) => {
                    ok = true;
                    break;
                }
                Err(IpcError::Closed) => {
                    *client = None;
                    if i + 1 < tries && wait_cancelable(stop_ev, 450) { return; }
                }
                Err(IpcError::TransientStartup(code)) => {
                    last_err = format!("Discord iniciando ({code})");
                    if i + 1 < tries && wait_cancelable(stop_ev, 600) { return; }
                }
                Err(IpcError::Timeout) => {
                    last_err = "Discord IPC no respondió a tiempo".into();
                    if i + 1 < tries && wait_cancelable(stop_ev, 600) { return; }
                }
                Err(e) => {
                    last_err = e.message();
                    if i + 1 < tries && wait_cancelable(stop_ev, 500) { return; }
                }
            }
        }
        if !ok {
            emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                status: DiscordStatus::Connected,
                discord_running: is_discord_ipc_available(),
                hint: if last_err.is_empty() { "No se pudo unir al canal".into() } else { last_err },
            });
            return;
        }
        let _ = minimize_discord_windows();
        if just_launched && !wait_cancelable(stop_ev, 400) {
            let _ = minimize_discord_windows();
        }
    } else if just_launched {
        let _ = minimize_discord_windows();
    }

    if let Some(c) = client.as_mut() {
        sync_initial_state(c, voice, tx, hwnd_raw, msg);
        emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
            status: DiscordStatus::Connected,
            discord_running: true,
            hint: if voice.in_call && !voice.channel_name.is_empty() {
                format!("Conectado a {}", voice.channel_name)
            } else if voice.in_call {
                "En llamada".into()
            } else {
                "Conectado".into()
            },
        });
        if connect_only {
            let pref = preferred_guild.as_ref().map(|(gid, _)| gid.as_str());
            fetch_channels_if_needed(
                c,
                DiscordSink { tx, hwnd_raw, msg },
                channels_loaded,
                true,
                pref,
                urgent_abort,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn do_leave_and_close(
    cfg: &mut DiscordConfig,
    client: &mut Option<DiscordIpcClient>,
    voice: &mut LiveVoice,
    stop_ev: HANDLE,
    leave_first: bool,
    tx: &Sender<DiscordEvent>,
    hwnd_raw: isize,
    msg: u32,
) {
    if leave_first && (client.is_some() || is_discord_ipc_available()) {
        for attempt in 0..2 {
            if client.is_none() {
                if let Ok(c) = connect_and_auth(cfg, stop_ev, tx, hwnd_raw, msg) {
                    *client = Some(c);
                } else {
                    break;
                }
            }
            match client.as_mut().unwrap().select_voice_channel(None) {
                Ok(()) => break,
                Err(IpcError::Closed) if attempt == 0 => { *client = None; }
                Err(_) => break,
            }
        }
    }
    *client = None;
    let _ = wait_cancelable(stop_ev, 150);
    let _ = close_discord_cleanly(true);
    *voice = LiveVoice::default();
    push_voice(tx, hwnd_raw, msg, voice);
    emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
        status: DiscordStatus::DiscordClosed,
        discord_running: false,
        hint: "Discord cerrado".into(),
    });
}
