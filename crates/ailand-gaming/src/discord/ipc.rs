//! Overlapped Discord desktop IPC Named Pipe transport (`\\.\pipe\discord-ipc-0..9`).
//! High-level RPC commands live in `commands.rs`.

use std::collections::VecDeque;
use std::time::Instant;

use ailand_core::{json_escape, parse_json};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, WaitForMultipleObjects, WaitForSingleObject,
};

const GENERIC_RW: u32 = 0xC000_0000;
pub const IPC_OP_HANDSHAKE: u32 = 0;
pub const IPC_OP_FRAME: u32 = 1;
pub const IPC_OP_CLOSE: u32 = 2;
pub const IPC_OP_PING: u32 = 3;
pub const IPC_OP_PONG: u32 = 4;
const MAX_FRAME_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone)]
pub enum IpcError {
    NotRunning,
    AuthRequired(i64),
    TransientStartup(i64),
    Cancelled,
    Closed,
    Timeout,
    Protocol(String),
}

impl IpcError {
    pub fn message(&self) -> String {
        match self {
            IpcError::NotRunning => "Discord de escritorio no está abierto".into(),
            IpcError::AuthRequired(c) => format!("Autorización requerida ({c})"),
            IpcError::TransientStartup(c) => format!("Discord iniciando ({c})"),
            IpcError::Cancelled => "Operación Discord cancelada".into(),
            IpcError::Closed => "Discord cerró la tubería IPC".into(),
            IpcError::Timeout => "Discord IPC no respondió a tiempo".into(),
            IpcError::Protocol(s) => s.clone(),
        }
    }
}

pub(super) fn parse_ipc_error(val: &ailand_core::JsonValue) -> IpcError {
    let code = val
        .get("data")
        .and_then(|d| d.get("code"))
        .and_then(|c| c.as_i64())
        .unwrap_or(0);
    let msg = val
        .get("data")
        .and_then(|d| d.get("message"))
        .and_then(|m| m.as_str())
        .unwrap_or("Error IPC");
    if matches!(code, 4003 | 4006 | 4009 | 5000) {
        return IpcError::AuthRequired(code);
    }
    if matches!(code, 1000 | 4005 | 5001 | 5002) {
        return IpcError::TransientStartup(code);
    }
    IpcError::Protocol(format!("{msg} ({code})"))
}

pub struct DiscordIpcClient {
    pipe: HANDLE,
    read_ev: HANDLE,
    write_ev: HANDLE,
    stop_ev: Option<HANDLE>,
    read_ov: Box<OVERLAPPED>,
    read_hdr: [u8; 8],
    hdr_pending: bool,
    sync_hdr_bytes: usize,
    buffered_frames: VecDeque<(u32, String)>,
    nonce_seq: u32,
}

impl DiscordIpcClient {
    pub fn connect(client_id: &str) -> Result<Self, IpcError> {
        Self::connect_with_stop(client_id, None)
    }

    pub fn connect_with_stop(client_id: &str, stop_ev: Option<HANDLE>) -> Result<Self, IpcError> {
        if stop_ev.is_some_and(|ev| unsafe { WaitForSingleObject(ev, 0) } == WAIT_OBJECT_0) {
            return Err(IpcError::Cancelled);
        }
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
                    FILE_FLAG_OVERLAPPED,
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
            return Err(IpcError::NotRunning);
        }
        let read_ev = unsafe { CreateEventW(None, true, false, None) }
            .map_err(|_| IpcError::Protocol("CreateEvent read".into()))?;
        let write_ev = match unsafe { CreateEventW(None, true, false, None) } {
            Ok(e) => e,
            Err(_) => {
                unsafe {
                    let _ = CloseHandle(read_ev);
                    let _ = CloseHandle(pipe);
                }
                return Err(IpcError::Protocol("CreateEvent write".into()));
            }
        };
        let mut client = Self {
            pipe,
            read_ev,
            write_ev,
            stop_ev,
            read_ov: Box::new(OVERLAPPED {
                hEvent: read_ev,
                ..Default::default()
            }),
            read_hdr: [0u8; 8],
            hdr_pending: false,
            sync_hdr_bytes: 0,
            buffered_frames: VecDeque::new(),
            nonce_seq: 1,
        };
        let hs = format!(r#"{{"v":1,"client_id":"{}"}}"#, json_escape(client_id.trim()));
        client.write_frame(IPC_OP_HANDSHAKE, &hs, 2_500)?;
        let (_op, ready) = client.read_frame(5_000)?;
        let val = parse_json(&ready)
            .ok_or_else(|| IpcError::Protocol("Handshake Discord IPC inválido".into()))?;
        if val.get("evt").and_then(|x| x.as_str()) == Some("ERROR") {
            return Err(parse_ipc_error(&val));
        }
        Ok(client)
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.stop_ev
            .is_some_and(|ev| unsafe { WaitForSingleObject(ev, 0) } == WAIT_OBJECT_0)
    }

    fn wait_io_or_stop(&self, io_ev: HANDLE, timeout_ms: u32) -> Result<(), IpcError> {
        let woke = match self.stop_ev {
            Some(sev) => unsafe { WaitForMultipleObjects(&[sev, io_ev], false, timeout_ms) }.0,
            None => {
                if unsafe { WaitForSingleObject(io_ev, timeout_ms) } == WAIT_OBJECT_0 {
                    WAIT_OBJECT_0.0 + 1
                } else {
                    u32::MAX
                }
            }
        };
        if self.stop_ev.is_some() && woke == WAIT_OBJECT_0.0 {
            Err(IpcError::Cancelled)
        } else if (self.stop_ev.is_some() && woke == WAIT_OBJECT_0.0 + 1)
            || (self.stop_ev.is_none() && woke == WAIT_OBJECT_0.0 + 1)
        {
            Ok(())
        } else {
            Err(IpcError::Timeout)
        }
    }

    pub fn arm_header_read(&mut self) -> Result<bool, IpcError> {
        if !self.buffered_frames.is_empty() || self.sync_hdr_bytes > 0 {
            return Ok(true);
        }
        if self.hdr_pending {
            return Ok(false);
        }
        unsafe { let _ = ResetEvent(self.read_ev); }
        self.read_ov.Anonymous.Anonymous.Offset = 0;
        self.read_ov.Anonymous.Anonymous.OffsetHigh = 0;
        self.read_ov.hEvent = self.read_ev;
        let mut n = 0u32;
        let res = unsafe {
            ReadFile(
                self.pipe,
                Some(&mut self.read_hdr),
                Some(&mut n),
                Some(&mut *self.read_ov),
            )
        };
        if res.is_ok() {
            // Track synchronous completion count so `finish_armed_frame` consumes the header
            // instead of dropping it and desyncing the pipe!
            self.sync_hdr_bytes = n as usize;
            self.hdr_pending = false;
            Ok(true)
        } else if unsafe { GetLastError() } == ERROR_IO_PENDING {
            self.hdr_pending = true;
            Ok(false)
        } else {
            Err(IpcError::Closed)
        }
    }

    fn read_frame_after_header(
        &self,
        hdr_got: usize,
        timeout_ms: u32,
    ) -> Result<Option<(u32, String)>, IpcError> {
        let mut hdr = self.read_hdr;
        if hdr_got < 8 {
            let mut rest = [0u8; 8];
            self.read_exact(&mut rest[..8 - hdr_got], timeout_ms)?;
            hdr[hdr_got..8].copy_from_slice(&rest[..8 - hdr_got]);
        }
        let op = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
        if len > MAX_FRAME_BYTES {
            return Err(IpcError::Protocol("Frame Discord IPC demasiado grande".into()));
        }
        let mut body = vec![0u8; len];
        self.read_exact(&mut body, timeout_ms)?;
        let text = String::from_utf8_lossy(&body).into_owned();
        if op == IPC_OP_PING {
            let _ = self.write_frame(IPC_OP_PONG, &text, 1_500);
            return Ok(None);
        }
        if op == IPC_OP_CLOSE {
            return Err(IpcError::Closed);
        }
        Ok(Some((op, text)))
    }

    /// Reads an incoming frame if a buffered frame, sync header, or pending overlapped read is ready.
    pub fn finish_armed_frame(
        &mut self,
        timeout_ms: u32,
    ) -> Result<Option<(u32, String)>, IpcError> {
        if let Some(frame) = self.buffered_frames.pop_front() {
            return Ok(Some(frame));
        }
        let hdr_got = if self.sync_hdr_bytes > 0 {
            let n = self.sync_hdr_bytes;
            self.sync_hdr_bytes = 0;
            n
        } else if self.hdr_pending {
            let mut n = 0u32;
            if unsafe { GetOverlappedResult(self.pipe, &*self.read_ov, &mut n, false) }.is_err() {
                return Ok(None);
            }
            self.hdr_pending = false;
            n as usize
        } else {
            return Ok(None);
        };
        self.read_frame_after_header(hdr_got, timeout_ms)
    }

    pub fn cancel_armed_read(&mut self) {
        if self.sync_hdr_bytes > 0 {
            let hdr_got = self.sync_hdr_bytes;
            self.sync_hdr_bytes = 0;
            if let Ok(Some(frame)) = self.read_frame_after_header(hdr_got, 500) {
                if self.buffered_frames.len() < 16 {
                    self.buffered_frames.push_back(frame);
                }
            }
            return;
        }
        if self.hdr_pending {
            let mut n = 0u32;
            let got = unsafe {
                let _ = CancelIoEx(self.pipe, Some(&*self.read_ov));
                GetOverlappedResult(self.pipe, &*self.read_ov, &mut n, true)
            };
            self.hdr_pending = false;
            // If bytes were already dequeued before cancellation took effect, finish & buffer the frame
            // so the pipe stream never loses its 8-byte header framing!
            if got.is_ok() && n > 0 {
                if let Ok(Some(frame)) = self.read_frame_after_header(n as usize, 500) {
                    if self.buffered_frames.len() < 16 {
                        self.buffered_frames.push_back(frame);
                    }
                }
            }
        }
    }

    pub(super) fn write_frame(
        &self,
        op: u32,
        json: &str,
        timeout_ms: u32,
    ) -> Result<(), IpcError> {
        if self.is_stopped() {
            return Err(IpcError::Cancelled);
        }
        let payload = json.as_bytes();
        let mut frame = Vec::with_capacity(8 + payload.len());
        frame.extend_from_slice(&op.to_le_bytes());
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(payload);
        unsafe { let _ = ResetEvent(self.write_ev); }
        let mut ov = Box::new(OVERLAPPED {
            hEvent: self.write_ev,
            ..Default::default()
        });
        let mut written = 0u32;
        let res = unsafe { WriteFile(self.pipe, Some(&frame), Some(&mut written), Some(&mut *ov)) };
        let io_res = if res.is_err() {
            if unsafe { GetLastError() } != ERROR_IO_PENDING {
                Err(IpcError::Closed)
            } else if let Err(err) = self.wait_io_or_stop(self.write_ev, timeout_ms) {
                unsafe {
                    let _ = CancelIoEx(self.pipe, Some(&*ov));
                    let mut n = 0u32;
                    let _ = GetOverlappedResult(self.pipe, &*ov, &mut n, true);
                }
                Err(err)
            } else if unsafe { GetOverlappedResult(self.pipe, &*ov, &mut written, false) }.is_err() {
                Err(IpcError::Closed)
            } else {
                Ok(())
            }
        } else {
            Ok(())
        };
        let frame_len = frame.len();
        super::oauth::zeroize_bytes(&mut frame);
        io_res?;
        if written as usize != frame_len {
            return Err(IpcError::Protocol("Escritura incompleta en Discord IPC".into()));
        }
        Ok(())
    }

    fn read_chunk(&self, dst: &mut [u8], timeout_ms: u32) -> Result<usize, IpcError> {
        if self.is_stopped() {
            return Err(IpcError::Cancelled);
        }
        unsafe { let _ = ResetEvent(self.read_ev); }
        let mut ov = Box::new(OVERLAPPED {
            hEvent: self.read_ev,
            ..Default::default()
        });
        let mut n = 0u32;
        let res = unsafe { ReadFile(self.pipe, Some(dst), Some(&mut n), Some(&mut *ov)) };
        if res.is_err() {
            if unsafe { GetLastError() } != ERROR_IO_PENDING {
                return Err(IpcError::Closed);
            }
            if let Err(err) = self.wait_io_or_stop(self.read_ev, timeout_ms) {
                unsafe {
                    let _ = CancelIoEx(self.pipe, Some(&*ov));
                    let mut tmp = 0u32;
                    let _ = GetOverlappedResult(self.pipe, &*ov, &mut tmp, true);
                }
                return Err(err);
            }
            if unsafe { GetOverlappedResult(self.pipe, &*ov, &mut n, false) }.is_err() {
                return Err(IpcError::Closed);
            }
        }
        if n == 0 {
            return Err(IpcError::Closed);
        }
        Ok(n as usize)
    }

    fn read_exact(&self, dst: &mut [u8], timeout_ms: u32) -> Result<(), IpcError> {
        let mut done = 0usize;
        while done < dst.len() {
            done += self.read_chunk(&mut dst[done..], timeout_ms)?;
        }
        Ok(())
    }

    pub(super) fn read_frame(&mut self, timeout_ms: u32) -> Result<(u32, String), IpcError> {
        loop {
            let mut hdr = [0u8; 8];
            self.read_exact(&mut hdr, timeout_ms)?;
            let op = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
            let len = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
            if len > MAX_FRAME_BYTES {
                return Err(IpcError::Protocol("Frame Discord IPC demasiado grande".into()));
            }
            let mut body = vec![0u8; len];
            self.read_exact(&mut body, timeout_ms)?;
            let text = String::from_utf8_lossy(&body).into_owned();
            if op == IPC_OP_PING {
                let _ = self.write_frame(IPC_OP_PONG, &text, 1_500);
                continue;
            }
            if op == IPC_OP_CLOSE {
                return Err(IpcError::Closed);
            }
            return Ok((op, text));
        }
    }

    pub(super) fn next_nonce(&mut self) -> String {
        self.nonce_seq = self.nonce_seq.wrapping_add(1);
        format!("ailand-{}-{}", self.nonce_seq, Instant::now().elapsed().subsec_nanos())
    }

    pub(super) fn push_buffered_frame(&mut self, frame: (u32, String)) {
        if self.buffered_frames.len() >= 32 {
            let _ = self.buffered_frames.pop_front();
        }
        self.buffered_frames.push_back(frame);
    }

    pub(super) fn send_raw_and_wait(
        &mut self,
        req: &str,
        nonce: &str,
        timeout_ms: u32,
    ) -> Result<String, IpcError> {
        self.cancel_armed_read();
        self.write_frame(IPC_OP_FRAME, req, 2_500.min(timeout_ms.max(500)))?;
        let deadline = Instant::now() + std::time::Duration::from_millis(timeout_ms as u64);
        for _ in 0..40 {
            if self.is_stopped() {
                return Err(IpcError::Cancelled);
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return Err(IpcError::Timeout);
            }
            let (op, resp) =
                self.read_frame(rem.as_millis().clamp(50, timeout_ms as u128) as u32)?;
            let Some(val) = parse_json(&resp) else {
                return Err(IpcError::Protocol("Respuesta Discord IPC JSON inválida".into()));
            };
            let r_nonce = val.get("nonce").and_then(|x| x.as_str()).unwrap_or("");
            let evt = val.get("evt").and_then(|x| x.as_str());
            if r_nonce.is_empty() && evt.is_some() && evt != Some("ERROR") {
                self.push_buffered_frame((op, resp));
                continue;
            }
            if !r_nonce.is_empty() && r_nonce != nonce {
                continue;
            }
            if evt == Some("ERROR") {
                return Err(parse_ipc_error(&val));
            }
            return Ok(resp);
        }
        Err(IpcError::Timeout)
    }

    pub fn send_cmd(
        &mut self,
        cmd: &str,
        args_json: &str,
        timeout_ms: u32,
    ) -> Result<String, IpcError> {
        let nonce = self.next_nonce();
        let mut req = format!(
            r#"{{"cmd":"{}","args":{},"nonce":"{}"}}"#,
            json_escape(cmd),
            args_json,
            nonce
        );
        let res = self.send_raw_and_wait(&req, &nonce, timeout_ms);
        super::oauth::zeroize_string(&mut req);
        res
    }

    /// Blocks via `WaitForMultipleObjects` at 0% CPU until stop, command, or pipe read event.
    pub fn wait_or_idle(&self, stop_ev: HANDLE, cmd_ev: HANDLE, timeout_ms: u32) -> u32 {
        let handles = [stop_ev, cmd_ev, self.read_ev];
        unsafe { WaitForMultipleObjects(&handles, false, timeout_ms) }.0
    }
}

impl Drop for DiscordIpcClient {
    fn drop(&mut self) {
        self.cancel_armed_read();
        if self.pipe != INVALID_HANDLE_VALUE {
            if !self.is_stopped() {
                let _ = self.write_frame(IPC_OP_CLOSE, "{}", 150);
            }
            unsafe {
                let _ = CloseHandle(self.pipe);
                let _ = CloseHandle(self.write_ev);
                let _ = CloseHandle(self.read_ev);
            }
        }
    }
}
