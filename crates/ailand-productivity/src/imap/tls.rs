//! Zero-dependency TLS 1.2/1.3 client stream powered by Windows SChannel (`secur32.dll`).
//! Used strictly by the opt-in IMAP IDLE watcher (0 OpenSSL, 0 rustls, 0 MB when off).

use std::ffi::c_void;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::ptr;
use std::time::Duration;

use windows::core::{w, HRESULT, HSTRING};
use windows::Win32::Foundation::{
    SEC_E_INCOMPLETE_MESSAGE, SEC_E_OK, SEC_I_CONTEXT_EXPIRED, SEC_I_CONTINUE_NEEDED,
};
use windows::Win32::Security::Authentication::Identity::{
    AcquireCredentialsHandleW, DecryptMessage, DeleteSecurityContext, EncryptMessage,
    FreeContextBuffer, FreeCredentialsHandle, InitializeSecurityContextW, QueryContextAttributesW,
    SecBuffer, SecBufferDesc, SecPkgContext_StreamSizes, SCHANNEL_CRED, SCHANNEL_CRED_VERSION,
    SCH_CRED_AUTO_CRED_VALIDATION, SCH_CRED_NO_DEFAULT_CREDS, SCH_USE_STRONG_CRYPTO,
    SECBUFFER_DATA, SECBUFFER_EMPTY, SECBUFFER_EXTRA, SECBUFFER_STREAM_HEADER,
    SECBUFFER_STREAM_TRAILER, SECBUFFER_TOKEN, SECBUFFER_VERSION, SECPKG_ATTR_STREAM_SIZES,
    SECPKG_CRED_OUTBOUND, ISC_REQ_ALLOCATE_MEMORY, ISC_REQ_CONFIDENTIALITY,
    ISC_REQ_EXTENDED_ERROR, ISC_REQ_REPLAY_DETECT, ISC_REQ_SEQUENCE_DETECT, ISC_REQ_STREAM,
    SECURITY_NATIVE_DREP,
};
use windows::Win32::Security::Credentials::SecHandle;

const TLS_RECORD_MAX: usize = 32 * 1024;

pub struct SchannelStream {
    tcp: TcpStream,
    cred: SecHandle,
    ctx: SecHandle,
    has_ctx: bool,
    sizes: SecPkgContext_StreamSizes,
    enc_buf: Vec<u8>,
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

        let sch_cred = SCHANNEL_CRED {
            dwVersion: SCHANNEL_CRED_VERSION,
            dwFlags: SCH_CRED_NO_DEFAULT_CREDS
                | SCH_CRED_AUTO_CRED_VALIDATION
                | SCH_USE_STRONG_CRYPTO,
            ..Default::default()
        };
        let mut cred = SecHandle::default();
        let mut expiry = 0i64;
        unsafe {
            AcquireCredentialsHandleW(
                None,
                w!("Microsoft Unified Security Protocol Provider"),
                SECPKG_CRED_OUTBOUND,
                None,
                Some((&sch_cred as *const SCHANNEL_CRED).cast::<c_void>()),
                None,
                None,
                &mut cred,
                Some(&mut expiry),
            )
            .map_err(|e| format!("TLS AcquireCredentialsHandle: {e}"))?;
        }

        let mut stream = Self {
            tcp,
            cred,
            ctx: SecHandle::default(),
            has_ctx: false,
            sizes: SecPkgContext_StreamSizes::default(),
            enc_buf: Vec::with_capacity(TLS_RECORD_MAX),
        };
        stream.handshake(host)?;
        Ok(stream)
    }

    fn handshake(&mut self, host: &str) -> Result<(), String> {
        let target = HSTRING::from(host);
        let flags = ISC_REQ_SEQUENCE_DETECT
            | ISC_REQ_REPLAY_DETECT
            | ISC_REQ_CONFIDENTIALITY
            | ISC_REQ_EXTENDED_ERROR
            | ISC_REQ_ALLOCATE_MEMORY
            | ISC_REQ_STREAM;

        let mut ctx_attr = 0u32;
        let mut expiry = 0i64;
        let mut out_buf = SecBuffer {
            cbBuffer: 0,
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: ptr::null_mut(),
        };
        let mut out_desc = SecBufferDesc {
            ulVersion: SECBUFFER_VERSION,
            cBuffers: 1,
            pBuffers: &mut out_buf,
        };

        // Initial ClientHello
        let mut status: HRESULT = unsafe {
            InitializeSecurityContextW(
                Some(&self.cred),
                None,
                Some(target.as_ptr()),
                flags,
                0,
                SECURITY_NATIVE_DREP,
                None,
                0,
                Some(&mut self.ctx),
                Some(&mut out_desc),
                &mut ctx_attr,
                Some(&mut expiry),
            )
        };
        if status == SEC_I_CONTINUE_NEEDED || status == SEC_E_OK {
            self.has_ctx = true;
            if !out_buf.pvBuffer.is_null() && out_buf.cbBuffer > 0 {
                let bytes = unsafe {
                    std::slice::from_raw_parts(out_buf.pvBuffer.cast::<u8>(), out_buf.cbBuffer as usize)
                };
                let write_res = self.tcp.write_all(bytes);
                unsafe { let _ = FreeContextBuffer(out_buf.pvBuffer); }
                write_res.map_err(|e| format!("TLS write ClientHello: {e}"))?;
            }
        } else {
            return Err(format!("TLS handshake inicio falló (0x{:08X})", status.0));
        }

        let mut tmp = [0u8; 8192];
        let mut steps = 0usize;
        while status == SEC_I_CONTINUE_NEEDED || status == SEC_E_INCOMPLETE_MESSAGE {
            steps += 1;
            if steps > 64 {
                return Err("TLS handshake excedió iteraciones".into());
            }
            if status == SEC_E_INCOMPLETE_MESSAGE || self.enc_buf.is_empty() {
                let n = self
                    .tcp
                    .read(&mut tmp)
                    .map_err(|_| "Timeout durante TLS handshake".to_string())?;
                if n == 0 {
                    return Err("Servidor cerró conexión durante TLS handshake".into());
                }
                self.enc_buf.extend_from_slice(&tmp[..n]);
            }

            let mut in_bufs = [
                SecBuffer {
                    cbBuffer: self.enc_buf.len() as u32,
                    BufferType: SECBUFFER_TOKEN,
                    pvBuffer: self.enc_buf.as_mut_ptr().cast::<c_void>(),
                },
                SecBuffer {
                    cbBuffer: 0,
                    BufferType: SECBUFFER_EMPTY,
                    pvBuffer: ptr::null_mut(),
                },
            ];
            let in_desc = SecBufferDesc {
                ulVersion: SECBUFFER_VERSION,
                cBuffers: 2,
                pBuffers: in_bufs.as_mut_ptr(),
            };
            out_buf = SecBuffer {
                cbBuffer: 0,
                BufferType: SECBUFFER_TOKEN,
                pvBuffer: ptr::null_mut(),
            };
            out_desc = SecBufferDesc {
                ulVersion: SECBUFFER_VERSION,
                cBuffers: 1,
                pBuffers: &mut out_buf,
            };

            status = unsafe {
                InitializeSecurityContextW(
                    Some(&self.cred),
                    Some(&self.ctx),
                    Some(target.as_ptr()),
                    flags,
                    0,
                    SECURITY_NATIVE_DREP,
                    Some(&in_desc),
                    0,
                    None,
                    Some(&mut out_desc),
                    &mut ctx_attr,
                    Some(&mut expiry),
                )
            };

            if status == SEC_E_INCOMPLETE_MESSAGE {
                continue;
            }

            // Preserve any trailing encrypted application bytes.
            if in_bufs[1].BufferType == SECBUFFER_EXTRA && in_bufs[1].cbBuffer > 0 {
                let extra = in_bufs[1].cbBuffer as usize;
                let keep_from = self.enc_buf.len().saturating_sub(extra);
                self.enc_buf.drain(..keep_from);
            } else {
                self.enc_buf.clear();
            }

            if !out_buf.pvBuffer.is_null() && out_buf.cbBuffer > 0 {
                let bytes = unsafe {
                    std::slice::from_raw_parts(out_buf.pvBuffer.cast::<u8>(), out_buf.cbBuffer as usize)
                };
                let write_res = self.tcp.write_all(bytes);
                unsafe { let _ = FreeContextBuffer(out_buf.pvBuffer); }
                write_res.map_err(|e| format!("TLS write handshake: {e}"))?;
            }

            if status == SEC_E_OK {
                break;
            }
            if status != SEC_I_CONTINUE_NEEDED {
                return Err(format!("TLS handshake falló (0x{:08X})", status.0));
            }
        }

        unsafe {
            QueryContextAttributesW(
                &self.ctx,
                SECPKG_ATTR_STREAM_SIZES,
                (&mut self.sizes as *mut SecPkgContext_StreamSizes).cast::<c_void>(),
            )
            .map_err(|e| format!("TLS StreamSizes: {e}"))?;
        }
        Ok(())
    }

    pub fn set_read_timeout(&self, dur: Option<Duration>) {
        let _ = self.tcp.set_read_timeout(dur);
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
                SecBuffer {
                    cbBuffer: hdr_len as u32,
                    BufferType: SECBUFFER_STREAM_HEADER,
                    pvBuffer: frame.as_mut_ptr().cast::<c_void>(),
                },
                SecBuffer {
                    cbBuffer: chunk.len() as u32,
                    BufferType: SECBUFFER_DATA,
                    pvBuffer: unsafe { frame.as_mut_ptr().add(hdr_len) }.cast::<c_void>(),
                },
                SecBuffer {
                    cbBuffer: trl_len as u32,
                    BufferType: SECBUFFER_STREAM_TRAILER,
                    pvBuffer: unsafe { frame.as_mut_ptr().add(hdr_len + chunk.len()) }.cast::<c_void>(),
                },
                SecBuffer {
                    cbBuffer: 0,
                    BufferType: SECBUFFER_EMPTY,
                    pvBuffer: ptr::null_mut(),
                },
            ];
            let desc = SecBufferDesc {
                ulVersion: SECBUFFER_VERSION,
                cBuffers: 4,
                pBuffers: bufs.as_mut_ptr(),
            };
            let st = unsafe { EncryptMessage(&self.ctx, 0, &desc, 0) };
            if st != SEC_E_OK {
                return Err(format!("TLS EncryptMessage falló (0x{:08X})", st.0));
            }
            let total = (bufs[0].cbBuffer + bufs[1].cbBuffer + bufs[2].cbBuffer) as usize;
            self.tcp
                .write_all(&frame[..total])
                .map_err(|_| "Error enviando datos TLS al servidor IMAP".to_string())?;
        }
        Ok(())
    }

    /// Reads and decrypts bytes into `out`. Returns `Ok(0)` on read timeout (non-fatal).
    pub fn read_some(&mut self, out: &mut Vec<u8>) -> Result<usize, String> {
        let mut tmp = [0u8; 8192];
        loop {
            if !self.enc_buf.is_empty() {
                let mut bufs = [
                    SecBuffer {
                        cbBuffer: self.enc_buf.len() as u32,
                        BufferType: SECBUFFER_DATA,
                        pvBuffer: self.enc_buf.as_mut_ptr().cast::<c_void>(),
                    },
                    SecBuffer {
                        cbBuffer: 0,
                        BufferType: SECBUFFER_EMPTY,
                        pvBuffer: ptr::null_mut(),
                    },
                    SecBuffer {
                        cbBuffer: 0,
                        BufferType: SECBUFFER_EMPTY,
                        pvBuffer: ptr::null_mut(),
                    },
                    SecBuffer {
                        cbBuffer: 0,
                        BufferType: SECBUFFER_EMPTY,
                        pvBuffer: ptr::null_mut(),
                    },
                ];
                let desc = SecBufferDesc {
                    ulVersion: SECBUFFER_VERSION,
                    cBuffers: 4,
                    pBuffers: bufs.as_mut_ptr(),
                };
                let st = unsafe { DecryptMessage(&self.ctx, &desc, 0, None) };
                if st == SEC_E_OK {
                    let mut produced = 0usize;
                    let mut extra_len = 0usize;
                    for b in &bufs {
                        if b.BufferType == SECBUFFER_DATA && !b.pvBuffer.is_null() && b.cbBuffer > 0 {
                            let s = unsafe {
                                std::slice::from_raw_parts(b.pvBuffer.cast::<u8>(), b.cbBuffer as usize)
                            };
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
                    if produced > 0 {
                        return Ok(produced);
                    }
                    continue;
                }
                if st == SEC_I_CONTEXT_EXPIRED {
                    return Err("Servidor cerró la sesión TLS".into());
                }
                if st != SEC_E_INCOMPLETE_MESSAGE {
                    return Err(format!("TLS DecryptMessage falló (0x{:08X})", st.0));
                }
            }

            match self.tcp.read(&mut tmp) {
                Ok(0) => return Err("Conexión IMAP cerrada por el servidor".into()),
                Ok(n) => self.enc_buf.extend_from_slice(&tmp[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Ok(0);
                }
                Err(_) => return Err("Error de lectura en socket IMAP".into()),
            }
        }
    }
}

impl Drop for SchannelStream {
    fn drop(&mut self) {
        unsafe {
            if self.has_ctx {
                let _ = DeleteSecurityContext(&self.ctx);
            }
            let _ = FreeCredentialsHandle(&self.cred);
        }
    }
}
