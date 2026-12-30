//! High-level Discord RPC commands (`AUTHORIZE`, `AUTHENTICATE`, voice, guilds, channels).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ailand_core::{json_escape, parse_json, DiscordParticipant, DiscordVoiceChannel};

use super::ipc::{DiscordIpcClient, IpcError, IPC_OP_FRAME};

impl DiscordIpcClient {
    pub fn authorize(&mut self, client_id: &str) -> Result<String, IpcError> {
        let args = format!(
            r#"{{"scopes":["rpc","rpc.voice.read","rpc.voice.write"],"client_id":"{}"}}"#,
            json_escape(client_id.trim())
        );
        // Allow user up to 60 s to click "Authorize" inside Discord desktop app.
        let raw = self.send_cmd("AUTHORIZE", &args, 60_000)?;
        let val = parse_json(&raw)
            .ok_or_else(|| IpcError::Protocol("Respuesta AUTHORIZE inválida".into()))?;
        val.get("data")
            .and_then(|d| d.get("code"))
            .and_then(|c| c.as_str())
            .map(str::to_string)
            .ok_or_else(|| IpcError::Protocol("AUTHORIZE no devolvió código".into()))
    }

    pub fn authenticate(&mut self, access_token: &str) -> Result<(), IpcError> {
        let args = format!(r#"{{"access_token":"{}"}}"#, json_escape(access_token.trim()));
        let _ = self.send_cmd("AUTHENTICATE", &args, 6_000)?;
        Ok(())
    }

    pub fn subscribe(&mut self, evt: &str, args_json: &str) -> Result<(), IpcError> {
        self.cancel_armed_read();
        let nonce = self.next_nonce();
        let req = format!(
            r#"{{"cmd":"SUBSCRIBE","evt":"{}","args":{},"nonce":"{}"}}"#,
            json_escape(evt),
            args_json,
            nonce
        );
        self.write_frame(IPC_OP_FRAME, &req, 1_500)?;
        let deadline = Instant::now() + Duration::from_millis(1_500);
        for _ in 0..24 {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(IpcError::Timeout);
            }
            let (_op, resp) = self.read_frame(rem.as_millis().clamp(50, 1_500) as u32)?;
            if let Some(val) = parse_json(&resp) {
                let r_nonce = val.get("nonce").and_then(|x| x.as_str()).unwrap_or("");
                if r_nonce == nonce {
                    return Ok(());
                }
                continue;
            }
            return Ok(());
        }
        Err(IpcError::Timeout)
    }

    pub fn get_voice_settings(&mut self) -> Result<(bool, bool), IpcError> {
        let raw = self.send_cmd("GET_VOICE_SETTINGS", "{}", 2_500)?;
        let val = parse_json(&raw)
            .ok_or_else(|| IpcError::Protocol("Respuesta IPC inválida".into()))?;
        let data = val.get("data").unwrap_or(&val);
        let mute = data.get("mute").and_then(|x| x.as_bool()).unwrap_or(false);
        let deaf = data.get("deaf").and_then(|x| x.as_bool()).unwrap_or(false);
        Ok((mute, deaf))
    }

    pub fn set_voice_mute(&mut self, mute: bool) -> Result<bool, IpcError> {
        let raw = self.send_cmd("SET_VOICE_SETTINGS", &format!(r#"{{"mute":{mute}}}"#), 2_500)?;
        let actual = parse_json(&raw)
            .and_then(|v| v.get("data").unwrap_or(&v).get("mute").and_then(|x| x.as_bool()))
            .unwrap_or(mute);
        Ok(actual)
    }

    pub fn set_voice_deaf(&mut self, deaf: bool) -> Result<bool, IpcError> {
        let raw = self.send_cmd("SET_VOICE_SETTINGS", &format!(r#"{{"deaf":{deaf}}}"#), 2_500)?;
        let actual = parse_json(&raw)
            .and_then(|v| v.get("data").unwrap_or(&v).get("deaf").and_then(|x| x.as_bool()))
            .unwrap_or(deaf);
        Ok(actual)
    }

    pub fn select_voice_channel(&mut self, channel_id: Option<&str>) -> Result<(), IpcError> {
        let args = match channel_id {
            Some(cid) => format!(r#"{{"channel_id":"{}","force":true}}"#, json_escape(cid)),
            None => r#"{"channel_id":null}"#.to_string(),
        };
        let _ = self.send_cmd("SELECT_VOICE_CHANNEL", &args, 5_000)?;
        Ok(())
    }

    pub fn get_selected_voice_channel(
        &mut self,
    ) -> Result<Option<(String, String, Vec<DiscordParticipant>)>, IpcError> {
        let raw = self.send_cmd("GET_SELECTED_VOICE_CHANNEL", "{}", 2_500)?;
        let Some(val) = parse_json(&raw) else {
            return Ok(None);
        };
        let Some(data) = val.get("data") else {
            return Ok(None);
        };
        let cid = data.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if cid.is_empty() {
            return Ok(None);
        }
        let cname = data
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Voz")
            .to_string();
        let mut parts = Vec::new();
        if let Some(arr) = data.get("voice_states").and_then(|v| v.as_array()) {
            for vs in arr.iter().take(6) {
                parts.push(parse_participant(vs));
            }
        }
        Ok(Some((cid.to_string(), cname, parts)))
    }

    pub fn load_voice_channels(
        &mut self,
        max_total: usize,
        preferred_guild_id: Option<&str>,
        abort: &AtomicBool,
    ) -> Result<Vec<DiscordVoiceChannel>, IpcError> {
        if abort.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        let g_raw = self.send_cmd("GET_GUILDS", "{}", 2_500)?;
        let Some(g_val) = parse_json(&g_raw) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        let Some(guilds) = g_val
            .get("data")
            .and_then(|d| d.get("guilds"))
            .and_then(|x| x.as_array())
        else {
            return Ok(out);
        };
        let mut ordered: Vec<(String, String)> = guilds
            .iter()
            .filter_map(|g| {
                let gid = g.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
                if gid.is_empty() {
                    return None;
                }
                let gname = g.get("name").and_then(|v| v.as_str()).unwrap_or("Servidor");
                Some((gid.to_string(), gname.to_string()))
            })
            .collect();
        if let Some(pref) = preferred_guild_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(pos) = ordered.iter().position(|(id, _)| id == pref) {
                let item = ordered.remove(pos);
                ordered.insert(0, item);
            }
        }
        for (gid, gname) in ordered.into_iter().take(24) {
            if out.len() >= max_total || abort.load(Ordering::Relaxed) {
                break;
            }
            let Ok(c_raw) = self.send_cmd(
                "GET_CHANNELS",
                &format!(r#"{{"guild_id":"{}"}}"#, json_escape(&gid)),
                2_000,
            ) else {
                continue;
            };
            let Some(c_val) = parse_json(&c_raw) else {
                continue;
            };
            if let Some(chans) = c_val
                .get("data")
                .and_then(|d| d.get("channels"))
                .and_then(|x| x.as_array())
            {
                for ch in chans {
                    let ctype = ch.get("type").and_then(|v| v.as_i64()).unwrap_or(-1);
                    if !matches!(ctype, 2 | 13) {
                        continue;
                    }
                    let cid = ch.get("id").and_then(|v| v.as_str()).unwrap_or("");
                    let cname = ch.get("name").and_then(|v| v.as_str()).unwrap_or("Voz");
                    if !cid.is_empty() {
                        out.push(DiscordVoiceChannel {
                            guild_id: gid.clone(),
                            guild_name: gname.clone(),
                            channel_id: cid.to_string(),
                            channel_name: cname.to_string(),
                        });
                        if out.len() >= max_total {
                            break;
                        }
                    }
                }
            }
        }
        Ok(out)
    }
}

pub(super) fn parse_participant(vs: &ailand_core::JsonValue) -> DiscordParticipant {
    let id = vs
        .get("user")
        .and_then(|u| u.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let name = vs
        .get("nick")
        .and_then(|v| v.as_str())
        .or_else(|| {
            vs.get("user")
                .and_then(|u| u.get("username"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("Usuario")
        .to_string();
    let st = vs.get("voice_state");
    let muted = st.and_then(|s| s.get("mute")).and_then(|v| v.as_bool()).unwrap_or(false)
        || st
            .and_then(|s| s.get("self_mute"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    let deaf = st.and_then(|s| s.get("deaf")).and_then(|v| v.as_bool()).unwrap_or(false)
        || st
            .and_then(|s| s.get("self_deaf"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    DiscordParticipant {
        id,
        name,
        speaking: false,
        muted,
        deaf,
    }
}
