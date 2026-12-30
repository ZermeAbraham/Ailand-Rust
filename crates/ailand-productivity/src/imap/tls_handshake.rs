//! SChannel TLS 1.2/1.3 handshake and renegotiation (`NewSessionTicket` / `KeyUpdate`).

use std::ffi::c_void;
use std::io::{Read, Write};
use std::ptr;

use windows::core::{HRESULT, HSTRING};
use windows::Win32::Foundation::{SEC_E_INCOMPLETE_MESSAGE, SEC_E_OK, SEC_I_CONTINUE_NEEDED};
use windows::Win32::Security::Authentication::Identity::{
    FreeContextBuffer, InitializeSecurityContextW, QueryContextAttributesW, SecBuffer,
    SecBufferDesc, SecPkgContext_StreamSizes, ISC_REQ_ALLOCATE_MEMORY, ISC_REQ_CONFIDENTIALITY,
    ISC_REQ_EXTENDED_ERROR, ISC_REQ_FLAGS, ISC_REQ_REPLAY_DETECT, ISC_REQ_SEQUENCE_DETECT,
    ISC_REQ_STREAM, SECBUFFER_EMPTY, SECBUFFER_EXTRA, SECBUFFER_TOKEN, SECBUFFER_VERSION,
    SECPKG_ATTR_STREAM_SIZES, SECURITY_NATIVE_DREP,
};

use super::tls::{SchannelStream, MAX_ENC_BUF_BYTES};

const HANDSHAKE_FLAGS: ISC_REQ_FLAGS = ISC_REQ_FLAGS(
    ISC_REQ_SEQUENCE_DETECT.0
        | ISC_REQ_REPLAY_DETECT.0
        | ISC_REQ_CONFIDENTIALITY.0
        | ISC_REQ_EXTENDED_ERROR.0
        | ISC_REQ_ALLOCATE_MEMORY.0
        | ISC_REQ_STREAM.0,
);

impl SchannelStream {
    pub(super) fn renegotiate(&mut self) -> Result<(), String> {
        let host = self.host.clone();
        let target = HSTRING::from(host.as_str());
        let mut status = SEC_I_CONTINUE_NEEDED;
        let (mut ctx_attr, mut expiry) = (0u32, 0i64);
        let mut tmp = [0u8; 8192];
        for _ in 0..32 {
            let mut in_bufs = [
                SecBuffer {
                    cbBuffer: self.enc_buf.len() as u32,
                    BufferType: SECBUFFER_TOKEN,
                    pvBuffer: if self.enc_buf.is_empty() { ptr::null_mut() } else { self.enc_buf.as_mut_ptr().cast() },
                },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: ptr::null_mut() },
            ];
            let in_desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 2, pBuffers: in_bufs.as_mut_ptr() };
            let mut out_buf = SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_TOKEN, pvBuffer: ptr::null_mut() };
            let mut out_desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 1, pBuffers: &mut out_buf };
            status = unsafe {
                InitializeSecurityContextW(
                    Some(&self.cred), Some(&self.ctx), Some(target.as_ptr()), HANDSHAKE_FLAGS,
                    0, SECURITY_NATIVE_DREP, Some(&in_desc), 0, None, Some(&mut out_desc),
                    &mut ctx_attr, Some(&mut expiry),
                )
            };
            if status == SEC_E_INCOMPLETE_MESSAGE {
                let n = (&*self.tcp).read(&mut tmp).map_err(|_| "Timeout durante renegociación TLS".to_string())?;
                if n == 0 { return Err("Servidor cerró conexión durante renegociación TLS".into()); }
                if self.enc_buf.len().saturating_add(n) > MAX_ENC_BUF_BYTES {
                    return Err("Buffer TLS excedió el límite durante renegociación".into());
                }
                self.enc_buf.extend_from_slice(&tmp[..n]);
                continue;
            }
            if in_bufs[1].BufferType == SECBUFFER_EXTRA && in_bufs[1].cbBuffer > 0 {
                let keep_from = self.enc_buf.len().saturating_sub(in_bufs[1].cbBuffer as usize);
                self.enc_buf.drain(..keep_from);
            } else {
                self.enc_buf.clear();
            }
            if !out_buf.pvBuffer.is_null() && out_buf.cbBuffer > 0 {
                let bytes = unsafe { std::slice::from_raw_parts(out_buf.pvBuffer.cast::<u8>(), out_buf.cbBuffer as usize) };
                let write_res = (&*self.tcp).write_all(bytes);
                unsafe { let _ = FreeContextBuffer(out_buf.pvBuffer); }
                write_res.map_err(|e| format!("TLS write renegotiate: {e}"))?;
            }
            if status == SEC_E_OK {
                unsafe {
                    QueryContextAttributesW(
                        &self.ctx, SECPKG_ATTR_STREAM_SIZES,
                        (&mut self.sizes as *mut SecPkgContext_StreamSizes).cast::<c_void>(),
                    ).map_err(|e| format!("TLS StreamSizes tras renegociación: {e}"))?;
                }
                return Ok(());
            }
            if status != SEC_I_CONTINUE_NEEDED {
                return Err(format!("TLS renegotiate falló (0x{:08X})", status.0));
            }
            if self.enc_buf.is_empty() {
                let n = (&*self.tcp).read(&mut tmp).map_err(|_| "Timeout en lectura TLS renegotiate".to_string())?;
                if n == 0 { return Err("Servidor cerró conexión en renegociación TLS".into()); }
                if self.enc_buf.len().saturating_add(n) > MAX_ENC_BUF_BYTES {
                    return Err("Buffer TLS excedió el límite durante renegociación".into());
                }
                self.enc_buf.extend_from_slice(&tmp[..n]);
            }
        }
        Err(format!("TLS renegotiate excedió iteraciones (0x{:08X})", status.0))
    }

    pub(super) fn handshake(&mut self, host: &str) -> Result<(), String> {
        let target = HSTRING::from(host);
        let (mut ctx_attr, mut expiry) = (0u32, 0i64);
        let mut out_buf = SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_TOKEN, pvBuffer: ptr::null_mut() };
        let mut out_desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 1, pBuffers: &mut out_buf };
        let mut status: HRESULT = unsafe {
            InitializeSecurityContextW(
                Some(&self.cred), None, Some(target.as_ptr()), HANDSHAKE_FLAGS,
                0, SECURITY_NATIVE_DREP, None, 0, Some(&mut self.ctx), Some(&mut out_desc),
                &mut ctx_attr, Some(&mut expiry),
            )
        };
        if status == SEC_I_CONTINUE_NEEDED || status == SEC_E_OK {
            self.has_ctx = true;
            if !out_buf.pvBuffer.is_null() && out_buf.cbBuffer > 0 {
                let bytes = unsafe { std::slice::from_raw_parts(out_buf.pvBuffer.cast::<u8>(), out_buf.cbBuffer as usize) };
                let write_res = (&*self.tcp).write_all(bytes);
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
            if steps > 64 { return Err("TLS handshake excedió iteraciones".into()); }
            if status == SEC_E_INCOMPLETE_MESSAGE || self.enc_buf.is_empty() {
                let n = (&*self.tcp).read(&mut tmp).map_err(|_| "Timeout durante TLS handshake".to_string())?;
                if n == 0 { return Err("Servidor cerró conexión durante TLS handshake".into()); }
                if self.enc_buf.len().saturating_add(n) > MAX_ENC_BUF_BYTES {
                    return Err("Buffer TLS excedió el límite durante handshake".into());
                }
                self.enc_buf.extend_from_slice(&tmp[..n]);
            }
            let mut in_bufs = [
                SecBuffer { cbBuffer: self.enc_buf.len() as u32, BufferType: SECBUFFER_TOKEN, pvBuffer: self.enc_buf.as_mut_ptr().cast() },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: ptr::null_mut() },
            ];
            let in_desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 2, pBuffers: in_bufs.as_mut_ptr() };
            out_buf = SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_TOKEN, pvBuffer: ptr::null_mut() };
            out_desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 1, pBuffers: &mut out_buf };
            status = unsafe {
                InitializeSecurityContextW(
                    Some(&self.cred), Some(&self.ctx), Some(target.as_ptr()), HANDSHAKE_FLAGS,
                    0, SECURITY_NATIVE_DREP, Some(&in_desc), 0, None, Some(&mut out_desc),
                    &mut ctx_attr, Some(&mut expiry),
                )
            };
            if status == SEC_E_INCOMPLETE_MESSAGE { continue; }
            if in_bufs[1].BufferType == SECBUFFER_EXTRA && in_bufs[1].cbBuffer > 0 {
                let keep_from = self.enc_buf.len().saturating_sub(in_bufs[1].cbBuffer as usize);
                self.enc_buf.drain(..keep_from);
            } else {
                self.enc_buf.clear();
            }
            if !out_buf.pvBuffer.is_null() && out_buf.cbBuffer > 0 {
                let bytes = unsafe { std::slice::from_raw_parts(out_buf.pvBuffer.cast::<u8>(), out_buf.cbBuffer as usize) };
                let write_res = (&*self.tcp).write_all(bytes);
                unsafe { let _ = FreeContextBuffer(out_buf.pvBuffer); }
                write_res.map_err(|e| format!("TLS write handshake: {e}"))?;
            }
            if status == SEC_E_OK { break; }
            if status != SEC_I_CONTINUE_NEEDED {
                return Err(format!("TLS handshake falló (0x{:08X})", status.0));
            }
        }
        unsafe {
            QueryContextAttributesW(
                &self.ctx, SECPKG_ATTR_STREAM_SIZES,
                (&mut self.sizes as *mut SecPkgContext_StreamSizes).cast::<c_void>(),
            ).map_err(|e| format!("TLS StreamSizes: {e}"))?;
        }
        Ok(())
    }
}
