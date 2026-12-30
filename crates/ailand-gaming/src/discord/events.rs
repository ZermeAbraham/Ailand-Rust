//! Discord RPC types, commands, events, and push-frame reducer.

use std::fmt;
use std::sync::mpsc::Sender;

use ailand_core::{parse_json, DiscordParticipant, DiscordStatus, DiscordVoiceChannel};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::commands::parse_participant;
use super::oauth::{zeroize_string, DiscordTokens};

#[derive(Clone)]
pub struct DiscordConfig {
    pub client_id: String,
    pub client_secret: String,
    pub access_token: String,
    pub refresh_token: String,
}

impl fmt::Debug for DiscordConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscordConfig")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .finish()
    }
}

impl Drop for DiscordConfig {
    fn drop(&mut self) {
        zeroize_string(&mut self.client_secret);
        zeroize_string(&mut self.access_token);
        zeroize_string(&mut self.refresh_token);
    }
}

#[derive(Debug, Clone)]
pub enum DiscordCmd {
    ConnectAndRefresh,
    LoadChannels,
    Authorize,
    ToggleMute,
    ToggleDeaf,
    JoinChannel(String),
    LeaveChannel,
    LeaveAndClose,
    CloseDiscord,
    LaunchAndConnect,
    LaunchAndJoin(Option<String>),
    LaunchAndJoinInvite(String),
    SetTabVisible(bool),
}

#[derive(Debug, Clone)]
pub enum DiscordEvent {
    StatusChanged {
        status: DiscordStatus,
        discord_running: bool,
        hint: String,
    },
    TokensUpdated(DiscordTokens),
    VoiceState {
        in_call: bool,
        channel_id: String,
        channel_name: String,
        muted: bool,
        deaf: bool,
        participants: Vec<DiscordParticipant>,
    },
    ChannelsLoaded(Vec<DiscordVoiceChannel>),
    AutoSelectedTarget {
        guild_name: String,
        channel_id: String,
        channel_name: String,
    },
    WorkerExited,
}

#[derive(Default)]
pub(super) struct LiveVoice {
    pub in_call: bool,
    pub channel_id: String,
    pub channel_name: String,
    pub subscribed_channel_id: Option<String>,
    pub muted: bool,
    pub deaf: bool,
    pub participants: Vec<DiscordParticipant>,
}

pub(super) struct PushResult {
    pub changed: bool,
    pub voice_channel_switched: bool,
}

pub(super) fn emit(tx: &Sender<DiscordEvent>, hwnd_raw: isize, msg: u32, ev: DiscordEvent) {
    let _ = tx.send(ev);
    if hwnd_raw != 0 && msg != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

pub(super) fn push_voice(tx: &Sender<DiscordEvent>, hwnd_raw: isize, msg: u32, v: &LiveVoice) {
    emit(
        tx,
        hwnd_raw,
        msg,
        DiscordEvent::VoiceState {
            in_call: v.in_call,
            channel_id: v.channel_id.clone(),
            channel_name: v.channel_name.clone(),
            muted: v.muted,
            deaf: v.deaf,
            participants: v.participants.clone(),
        },
    );
}

pub(super) fn handle_push_frame(raw: &str, voice: &mut LiveVoice) -> PushResult {
    let none = PushResult {
        changed: false,
        voice_channel_switched: false,
    };
    let Some(val) = parse_json(raw) else {
        return none;
    };
    let evt = val.get("evt").and_then(|v| v.as_str()).unwrap_or("");
    let Some(data) = val.get("data") else {
        return none;
    };
    match evt {
        "VOICE_SETTINGS_UPDATE" => {
            voice.muted = data.get("mute").and_then(|v| v.as_bool()).unwrap_or(voice.muted);
            voice.deaf = data.get("deaf").and_then(|v| v.as_bool()).unwrap_or(voice.deaf);
            PushResult { changed: true, voice_channel_switched: false }
        }
        "VOICE_CHANNEL_SELECT" => {
            let cid = data.get("channel_id").and_then(|v| v.as_str()).unwrap_or("");
            let switched = cid != voice.channel_id;
            if cid.is_empty() {
                voice.in_call = false;
                voice.channel_id.clear();
                voice.channel_name.clear();
                voice.participants.clear();
            } else {
                if switched {
                    voice.channel_name.clear();
                    voice.participants.clear();
                }
                voice.in_call = true;
                voice.channel_id = cid.to_string();
            }
            PushResult { changed: true, voice_channel_switched: switched }
        }
        "VOICE_STATE_CREATE" | "VOICE_STATE_UPDATE" => {
            let p = parse_participant(data);
            if p.id.is_empty() {
                return none;
            }
            if let Some(existing) = voice.participants.iter_mut().find(|x| x.id == p.id) {
                existing.name = p.name;
                existing.muted = p.muted;
                existing.deaf = p.deaf;
            } else if voice.participants.len() < 6 {
                voice.participants.push(p);
            }
            PushResult { changed: true, voice_channel_switched: false }
        }
        "VOICE_STATE_DELETE" => {
            let uid = data
                .get("user")
                .and_then(|u| u.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let before = voice.participants.len();
            voice.participants.retain(|p| p.id != uid);
            PushResult {
                changed: voice.participants.len() != before,
                voice_channel_switched: false,
            }
        }
        "SPEAKING_START" | "SPEAKING_STOP" => {
            let uid = data.get("user_id").and_then(|v| v.as_str()).unwrap_or("");
            let sp = evt == "SPEAKING_START";
            if let Some(p) = voice.participants.iter_mut().find(|p| p.id == uid) {
                p.speaking = sp;
                return PushResult { changed: true, voice_channel_switched: false };
            }
            none
        }
        _ => none,
    }
}

pub(crate) fn is_urgent_cmd(cmd: &DiscordCmd) -> bool {
    matches!(
        cmd,
        DiscordCmd::ToggleMute
            | DiscordCmd::ToggleDeaf
            | DiscordCmd::JoinChannel(_)
            | DiscordCmd::LeaveChannel
            | DiscordCmd::LaunchAndConnect
            | DiscordCmd::LaunchAndJoin(_)
            | DiscordCmd::LaunchAndJoinInvite(_)
            | DiscordCmd::LeaveAndClose
            | DiscordCmd::CloseDiscord
    )
}

/// Orders drained Discord commands so voice/lifecycle commands ALWAYS preempt list refreshes.
pub(crate) fn sort_discord_cmds(cmds: Vec<DiscordCmd>) -> Vec<DiscordCmd> {
    let (mut urgent, mut normal) = (Vec::new(), Vec::new());
    for cmd in cmds {
        if is_urgent_cmd(&cmd) { urgent.push(cmd); } else { normal.push(cmd); }
    }
    urgent.extend(normal);
    urgent
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urgent_voice_commands_preempt_channel_fetches() {
        let sorted = sort_discord_cmds(vec![
            DiscordCmd::LoadChannels,
            DiscordCmd::SetTabVisible(true),
            DiscordCmd::ToggleMute,
            DiscordCmd::ConnectAndRefresh,
            DiscordCmd::LeaveChannel,
        ]);
        assert!(matches!(sorted[0], DiscordCmd::ToggleMute));
        assert!(matches!(sorted[1], DiscordCmd::LeaveChannel));
        assert!(matches!(sorted[2], DiscordCmd::LoadChannels));
        assert!(matches!(sorted[3], DiscordCmd::SetTabVisible(true)));
        assert!(matches!(sorted[4], DiscordCmd::ConnectAndRefresh));
    }
}
