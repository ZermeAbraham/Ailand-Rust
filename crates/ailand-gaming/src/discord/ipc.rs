//! Low-level Discord desktop IPC Named Pipe framing (`\\.\pipe\discord-ipc-0..9`).
//! On-demand only: 0 threads and 0 MB RAM when idle.

use std::time::Instant;

use ailand_core::{json_escape, parse_json};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

const GENERIC_RW: u32 = 0xC000_0000;
const IPC_OP_HANDSHAKE: u32 = 0;
const IPC_OP_FRAME: u32 = 1;
const IPC_OP_CLOSE: u32 = 2;
const MAX_FRAME_BYTES: usize = 512 * 1024;

pub struct DiscordIpcClient {
    pipe: HANDLE,
    nonce_seq: u32,
}

impl DiscordIpcClient {
    pub fn connect(client_id: &str) -> Result<Self, String> {
        let mut pipe = INVALID_HANDLE_VALUE;
        for idx in 0..10 {
            let name = HSTRING::from(format!(r"\\.\pipe\discord-ipc-{idx}"));
            let h = unsafe {
                CreateFileW(
                    PCWSTR(name.as_ptr()),
                    GENERIC_RW,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    Default::default(),
                    None,
                )
            };
            if let Ok(handle) = h {
                if handle != INVALID_HANDLE_VALUE {
                    pipe = handle;
                    break;
                }
            }
        }
        if pipe == INVALID_HANDLE_VALUE {
            return Err("Discord de escritorio no está abierto".into());
        }
        let client = Self { pipe, nonce_seq: 1 };
        let hs = format!(r#"{{"v":1,"client_id":"{}"}}"#, json_escape(client_id.trim()));
        client.write_frame(IPC_OP_HANDSHAKE, &hs)?;
        let _ = client.read_frame()?;
        Ok(client)
    }

    fn write_frame(&self, op: u32, json: &str) -> Result<(), String> {
        let payload = json.as_bytes();
        let mut frame = Vec::with_capacity(8 + payload.len());
        frame.extend_from_slice(&op.to_le_bytes());
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(payload);
        let mut written = 0u32;
        unsafe {
            WriteFile(self.pipe, Some(&frame), Some(&mut written), None)
                .map_err(|_| "Error escribiendo en Discord IPC".to_string())?;
        }
        if written as usize != frame.len() {
            return Err("Escritura incompleta en Discord IPC".into());
        }
        Ok(())
    }

    fn read_exact(&self, dst: &mut [u8]) -> Result<(), String> {
        let mut done = 0usize;
        while done < dst.len() {
            let mut n = 0u32;
            unsafe {
                ReadFile(self.pipe, Some(&mut dst[done..]), Some(&mut n), None)
                    .map_err(|_| "Error leyendo respuesta de Discord IPC".to_string())?;
            }
            if n == 0 {
                return Err("Discord cerró la tubería IPC".into());
            }
            done += n as usize;
        }
        Ok(())
    }

    fn read_frame(&self) -> Result<(u32, String), String> {
        let mut hdr = [0u8; 8];
        self.read_exact(&mut hdr)?;
        let op = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
        if len > MAX_FRAME_BYTES {
            return Err("Frame Discord IPC demasiado grande".into());
        }
        let mut body = vec![0u8; len];
        self.read_exact(&mut body)?;
        Ok((op, String::from_utf8_lossy(&body).into_owned()))
    }

    fn next_nonce(&mut self) -> String {
        self.nonce_seq = self.nonce_seq.wrapping_add(1);
        format!("ailand-{}-{}", self.nonce_seq, Instant::now().elapsed().subsec_nanos())
    }

    pub fn send_cmd(&mut self, cmd: &str, args_json: &str) -> Result<String, String> {
        let nonce = self.next_nonce();
        let req = format!(
            r#"{{"cmd":"{}","args":{},"nonce":"{}"}}"#,
            json_escape(cmd),
            args_json,
            nonce
        );
        self.write_frame(IPC_OP_FRAME, &req)?;
        let (_op, resp) = self.read_frame()?;
        Ok(resp)
    }

    /// Reads current Discord voice mute/deaf status (requires authorized IPC session).
    pub fn get_voice_mute_deaf(&mut self) -> Result<(bool, bool), String> {
        let raw = self.send_cmd("GET_VOICE_SETTINGS", "{}")?;
        let val = parse_json(&raw).ok_or("Respuesta IPC inválida")?;
        let data = val.get("data").unwrap_or(&val);
        let mute = data.get("mute").and_then(|x| x.as_bool()).unwrap_or(false);
        let deaf = data.get("deaf").and_then(|x| x.as_bool()).unwrap_or(false);
        Ok((mute, deaf))
    }

    pub fn set_voice_mute(&mut self, mute: bool) -> Result<(), String> {
        let args = format!(r#"{{"mute":{mute}}}"#);
        let _ = self.send_cmd("SET_VOICE_SETTINGS", &args)?;
        Ok(())
    }

    pub fn set_voice_deaf(&mut self, deaf: bool) -> Result<(), String> {
        let args = format!(r#"{{"deaf":{deaf}}}"#);
        let _ = self.send_cmd("SET_VOICE_SETTINGS", &args)?;
        Ok(())
    }
}

impl Drop for DiscordIpcClient {
    fn drop(&mut self) {
        if self.pipe != INVALID_HANDLE_VALUE {
            let _ = self.write_frame(IPC_OP_CLOSE, "{}");
            unsafe {
                let _ = CloseHandle(self.pipe);
            }
        }
    }
}
