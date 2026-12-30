//! Zero-dependency TLS 1.2/1.3 client stream powered by Windows SChannel (`secur32.dll`).
//! Handshake/renegotiation live in `tls_handshake.rs`.

use std::ffi::c_void;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::os::windows::io::AsRawSocket;
use std::ptr;
use std::sync::Arc;
use std::time::Duration;

use windows::core::w;
use windows::Win32::Foundation::{
    HANDLE, SEC_E_INCOMPLETE_MESSAGE, SEC_E_OK, SEC_I_CONTEXT_EXPIRED, SEC_I_RENEGOTIATE,
    WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Networking::WinSock::{
    setsockopt, WSACloseEvent, WSACreateEvent, WSAEnumNetworkEvents, WSAEventSelect, WSAResetEvent,
    FD_CLOSE, FD_READ, SOCKET, SOL_SOCKET, SO_KEEPALIVE, WSAEVENT, WSANETWORKEVENTS,
};
use windows::Win32::Security::Authentication::Identity::{
    AcquireCredentialsHandleW, DecryptMessage, DeleteSecurityContext, EncryptMessage,
    FreeCredentialsHandle, SecBuffer, SecBufferDesc, SecPkgContext_StreamSizes, SCHANNEL_CRED,
    SCHANNEL_CRED_FLAGS, SCHANNEL_CRED_VERSION, SCH_CRED_AUTO_CRED_VALIDATION,
    SCH_CRED_NO_DEFAULT_CREDS, SCH_USE_STRONG_CRYPTO, SECBUFFER_DATA, SECBUFFER_EMPTY,
    SECBUFFER_EXTRA, SECBUFFER_STREAM_HEADER, SECBUFFER_STREAM_TRAILER, SECBUFFER_VERSION,
    SECPKG_CRED_OUTBOUND,
};
use windows::Win32::Security::Credentials::SecHandle;

const TLS_RECORD_MAX: usize = 32 * 1024;
pub(super) const MAX_ENC_BUF_BYTES: usize = 256 * 1024;
// schannel.h revocation flags: reject revoked certs while tolerating servers without CRL/OCSP.
const SCH_CRED_IGNORE_NO_REVOCATION_CHECK: u32 = 0x0000_0080;
const SCH_CRED_IGNORE_REVOCATION_OFFLINE: u32 = 0x0000_0100;
const SCH_CRED_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT: u32 = 0x0000_0400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitOutcome {
    Readable,
    Closed,
    WakeOrStop,
    Timeout,
}

pub struct SchannelStream {
    pub(super) host: String,
    pub(super) tcp: Arc<TcpStream>,
    pub(super) cred: SecHandle,
    pub(super) ctx: SecHandle,
    pub(super) has_ctx: bool,
    pub(super) sizes: SecPkgContext_StreamSizes,
    pub(super) enc_buf: Vec<u8>,
    sock_event: WSAEVENT,
}

impl SchannelStream {
    pub fn connect(host: &str, port: u16, timeout_ms: u64) -> Result<Self, String> {
        let addr = format!("{host}:{port}")
            .to_socket_addrs()
            .map_err(|_| "No se pudo resolver el servidor IMAP".to_string())?
            .next()
            .ok_or_else(|| "Dirección IMAP no encontrada".to_string())?;
        let timeout = Duration::from_millis(timeout_ms);
        let tcp = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|_| "No se pudo conectar al puerto IMAP (TLS)".to_string())?;
        let _ = tcp.set_read_timeout(Some(timeout));
        let _ = tcp.set_write_timeout(Some(timeout));
        let _ = tcp.set_nodelay(true);
        let ka: i32 = 1;
        unsafe {
            let _ = setsockopt(
                SOCKET(tcp.as_raw_socket() as usize),
                SOL_SOCKET,
                SO_KEEPALIVE,
                Some(std::slice::from_raw_parts((&ka as *const i32).cast::<u8>(), 4)),
            );
        }
        let sch_cred = SCHANNEL_CRED {
            dwVersion: SCHANNEL_CRED_VERSION,
            dwFlags: SCH_CRED_NO_DEFAULT_CREDS
                | SCH_CRED_AUTO_CRED_VALIDATION
                | SCH_USE_STRONG_CRYPTO
                | SCHANNEL_CRED_FLAGS(
                    SCH_CRED_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT
                        | SCH_CRED_IGNORE_NO_REVOCATION_CHECK
                        | SCH_CRED_IGNORE_REVOCATION_OFFLINE,
                ),
            ..Default::default()
        };
        let mut cred = SecHandle::default();
        let mut expiry = 0i64;
        unsafe {
            AcquireCredentialsHandleW(
                None, w!("Microsoft Unified Security Protocol Provider"), SECPKG_CRED_OUTBOUND,
                None, Some((&sch_cred as *const SCHANNEL_CRED).cast::<c_void>()),
                None, None, &mut cred, Some(&mut expiry),
            ).map_err(|e| format!("TLS AcquireCredentialsHandle: {e}"))?;
        }
        let sock_event = unsafe { WSACreateEvent() }
            .map_err(|_| "No se pudo crear evento Winsock para IMAP".to_string())?;
        let mut stream = Self {
            host: host.to_string(),
            tcp: Arc::new(tcp),
            cred,
            ctx: SecHandle::default(),
            has_ctx: false,
            sizes: SecPkgContext_StreamSizes::default(),
            enc_buf: Vec::with_capacity(TLS_RECORD_MAX),
            sock_event,
        };
        stream.handshake(host)?;
        Ok(stream)
    }

    pub fn tcp_handle(&self) -> Arc<TcpStream> { Arc::clone(&self.tcp) }
    pub fn shutdown(&self) { let _ = self.tcp.shutdown(Shutdown::Both); }
    pub fn has_pending_encrypted(&self) -> bool { !self.enc_buf.is_empty() }
    pub fn set_read_timeout(&self, dur: Option<Duration>) { let _ = self.tcp.set_read_timeout(dur); }

    /// Blocks at 0% CPU until socket readable/closed, `wake_ev`/`stop_ev`, or timeout.
    /// Restores blocking mode on exit so SChannel reads/writes never see spurious `WouldBlock`.
    pub fn wait_readable_or_events(&self, wake_ev: HANDLE, stop_ev: HANDLE, timeout_ms: u32) -> WaitOutcome {
        if !self.enc_buf.is_empty() { return WaitOutcome::Readable; }
        let sock_h = HANDLE(self.sock_event.0 as *mut c_void);
        if sock_h.0.is_null() { return WaitOutcome::Readable; }
        let sock = SOCKET(self.tcp.as_raw_socket() as usize);
        unsafe { let _ = WSAEventSelect(sock, Some(self.sock_event), (FD_READ | FD_CLOSE) as i32); }
        let handles = [stop_ev, wake_ev, sock_h];
        let res = unsafe { windows::Win32::System::Threading::WaitForMultipleObjects(&handles, false, timeout_ms) };
        let outcome = if res == WAIT_TIMEOUT {
            unsafe { let _ = WSAResetEvent(self.sock_event); }
            WaitOutcome::Timeout
        } else if res == WAIT_FAILED {
            unsafe { let _ = WSAResetEvent(self.sock_event); }
            WaitOutcome::Closed
        } else if res == WAIT_OBJECT_0 || res.0 == WAIT_OBJECT_0.0 + 1 {
            unsafe { let _ = WSAResetEvent(self.sock_event); }
            WaitOutcome::WakeOrStop
        } else if res.0 == WAIT_OBJECT_0.0 + 2 {
            let mut net = WSANETWORKEVENTS::default();
            unsafe { let _ = WSAEnumNetworkEvents(sock, self.sock_event, &mut net); }
            if (net.lNetworkEvents & FD_CLOSE as i32) != 0 && (net.lNetworkEvents & FD_READ as i32) == 0 {
                WaitOutcome::Closed
            } else {
                WaitOutcome::Readable
            }
        } else {
            unsafe { let _ = WSAResetEvent(self.sock_event); }
            WaitOutcome::Closed
        };
        unsafe { let _ = WSAEventSelect(sock, None, 0); }
        let _ = self.tcp.set_nonblocking(false);
        outcome
    }

    pub fn write_all(&mut self, data: &[u8]) -> Result<(), String> {
        let hdr_len = self.sizes.cbHeader as usize;
        let trl_len = self.sizes.cbTrailer as usize;
        let max_msg = (self.sizes.cbMaximumMessage as usize).max(1024);
        let mut frame = Vec::with_capacity(hdr_len + max_msg.min(data.len()) + trl_len);
        for chunk in data.chunks(max_msg) {
            frame.clear();
            frame.resize(hdr_len + chunk.len() + trl_len, 0);
            frame[hdr_len..hdr_len + chunk.len()].copy_from_slice(chunk);
            let mut bufs = [
                SecBuffer { cbBuffer: hdr_len as u32, BufferType: SECBUFFER_STREAM_HEADER, pvBuffer: frame.as_mut_ptr().cast() },
                SecBuffer { cbBuffer: chunk.len() as u32, BufferType: SECBUFFER_DATA, pvBuffer: unsafe { frame.as_mut_ptr().add(hdr_len) }.cast() },
                SecBuffer { cbBuffer: trl_len as u32, BufferType: SECBUFFER_STREAM_TRAILER, pvBuffer: unsafe { frame.as_mut_ptr().add(hdr_len + chunk.len()) }.cast() },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: ptr::null_mut() },
            ];
            let desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 4, pBuffers: bufs.as_mut_ptr() };
            let st = unsafe { EncryptMessage(&self.ctx, 0, &desc, 0) };
            if st != SEC_E_OK { return Err(format!("TLS EncryptMessage falló (0x{:08X})", st.0)); }
            let total = (bufs[0].cbBuffer + bufs[1].cbBuffer + bufs[2].cbBuffer) as usize;
            (&*self.tcp).write_all(&frame[..total]).map_err(|_| "Error enviando datos TLS al servidor IMAP".to_string())?;
        }
        Ok(())
    }

    pub fn read_some(&mut self, out: &mut Vec<u8>) -> Result<usize, String> {
        let mut tmp = [0u8; 8192];
        loop {
            if !self.enc_buf.is_empty() {
                let mut bufs = [
                    SecBuffer { cbBuffer: self.enc_buf.len() as u32, BufferType: SECBUFFER_DATA, pvBuffer: self.enc_buf.as_mut_ptr().cast() },
                    SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: ptr::null_mut() },
                    SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: ptr::null_mut() },
                    SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: ptr::null_mut() },
                ];
                let desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 4, pBuffers: bufs.as_mut_ptr() };
                let st = unsafe { DecryptMessage(&self.ctx, &desc, 0, None) };
                if st == SEC_E_OK {
                    let (mut produced, mut extra_len) = (0usize, 0usize);
                    for b in &bufs {
                        if b.BufferType == SECBUFFER_DATA && !b.pvBuffer.is_null() && b.cbBuffer > 0 {
                            let s = unsafe { std::slice::from_raw_parts(b.pvBuffer.cast::<u8>(), b.cbBuffer as usize) };
                            out.extend_from_slice(s);
                            produced += s.len();
                        } else if b.BufferType == SECBUFFER_EXTRA && b.cbBuffer > 0 {
                            extra_len = b.cbBuffer as usize;
                        }
                    }
                    if extra_len > 0 {
                        let keep_from = self.enc_buf.len().saturating_sub(extra_len);
                        self.enc_buf.drain(..keep_from);
                    } else {
                        self.enc_buf.clear();
                    }
                    if produced > 0 { return Ok(produced); }
                    continue;
                }
                if st == SEC_I_RENEGOTIATE {
                    let extra_len = bufs.iter().find(|b| b.BufferType == SECBUFFER_EXTRA).map(|b| b.cbBuffer as usize).unwrap_or(0);
                    if extra_len > 0 {
                        let keep_from = self.enc_buf.len().saturating_sub(extra_len);
                        self.enc_buf.drain(..keep_from);
                    } else {
                        self.enc_buf.clear();
                    }
                    self.renegotiate()?;
                    continue;
                }
                if st == SEC_I_CONTEXT_EXPIRED { return Err("Servidor cerró la sesión TLS".into()); }
                if st != SEC_E_INCOMPLETE_MESSAGE { return Err(format!("TLS DecryptMessage falló (0x{:08X})", st.0)); }
            }
            match (&*self.tcp).read(&mut tmp) {
                Ok(0) => return Err("Conexión IMAP cerrada por el servidor".into()),
                Ok(n) => {
                    if self.enc_buf.len().saturating_add(n) > MAX_ENC_BUF_BYTES {
                        return Err("Buffer TLS excedió el límite de seguridad".into());
                    }
                    self.enc_buf.extend_from_slice(&tmp[..n]);
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(0),
                Err(_) => return Err("Error de lectura en socket IMAP".into()),
            }
        }
    }
}

impl Drop for SchannelStream {
    fn drop(&mut self) {
        self.shutdown();
        unsafe {
            if self.sock_event.0 != 0 {
                let _ = WSAEventSelect(SOCKET(self.tcp.as_raw_socket() as usize), None, 0);
                let _ = WSACloseEvent(self.sock_event);
            }
            if self.has_ctx { let _ = DeleteSecurityContext(&self.ctx); }
            let _ = FreeCredentialsHandle(&self.cred);
        }
    }
}
