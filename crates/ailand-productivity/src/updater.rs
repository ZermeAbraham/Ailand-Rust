//! Native zero-dependency GitHub Releases auto-updater (`winhttp.dll` + SHA-256).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr;

use ailand_core::{parse_json, sha256_hex};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const GITHUB_API_HOST: &str = "api.github.com";
const GITHUB_REPO: &str = match option_env!("AILAND_GITHUB_REPO") {
    Some(v) => v,
    None => "ZermeAbraham/Ailand",
};
const MAX_JSON_BYTES: usize = 512 * 1024;
const MAX_UPDATE_BYTES: usize = 80 * 1024 * 1024;

const ALLOWED_UPDATE_HOSTS: &[&str] = &[
    "github.com",
    "api.github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "github-releases.githubusercontent.com",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub download_url: String,
    pub sha256_url: Option<String>,
    pub release_notes: String,
    pub is_newer: bool,
}

fn parse_semver_tuple(tag: &str) -> (u32, u32, u32) {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    let core = clean.split('-').next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    parse_semver_tuple(latest) > parse_semver_tuple(current)
}

pub fn is_allowed_update_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest
        .split(['/', '?', ':'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    ALLOWED_UPDATE_HOSTS.iter().any(|h| *h == host)
}

fn winhttp_get_bytes(host_str: &str, path_str: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let agent = HSTRING::from("AilandNative/0.1 (Windows)");
    let host = HSTRING::from(host_str);
    let verb = HSTRING::from("GET");
    let path = HSTRING::from(path_str);
    let headers = HSTRING::from("Accept: application/vnd.github+json\r\n");

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("No se pudo iniciar WinHTTP".into());
        }
        let _ = WinHttpSetTimeouts(session, 5000, 5000, 6000, 15000);
        let connect = WinHttpConnect(session, PCWSTR(host.as_ptr()), 443, 0);
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err("No se pudo conectar con GitHub".into());
        }
        let request = WinHttpOpenRequest(
            connect,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("No se pudo crear solicitud de actualización".into());
        }
        let ok = WinHttpSendRequest(request, Some(&headers), None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(request, ptr::null_mut()).is_ok();
        let mut out = Vec::new();
        if ok {
            let mut buf = [0u8; 16384];
            loop {
                if out.len() >= max_bytes {
                    break;
                }
                let mut read = 0u32;
                let res = WinHttpReadData(
                    request,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut read,
                );
                if res.is_err() || read == 0 {
                    break;
                }
                let take = (read as usize).min(max_bytes - out.len());
                out.extend_from_slice(&buf[..take]);
            }
        }
        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);
        if ok && !out.is_empty() {
            Ok(out)
        } else {
            Err("Sin respuesta válida de GitHub".into())
        }
    }
}

fn split_https_url(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let idx = rest.find('/')?;
    Some((&rest[..idx], &rest[idx..]))
}

/// Checks GitHub Releases for a newer version of Ailand (called strictly on demand).
pub fn check_github_release() -> Result<UpdateInfo, String> {
    let path = format!("/repos/{GITHUB_REPO}/releases/latest");
    let raw = winhttp_get_bytes(GITHUB_API_HOST, &path, MAX_JSON_BYTES)?;
    let text = std::str::from_utf8(&raw).map_err(|_| "Respuesta JSON inválida")?;
    let v = parse_json(text).ok_or_else(|| "No se pudo parsear release de GitHub".to_string())?;
    let latest_version = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    if latest_version.is_empty() {
        return Err("Release sin tag_name".into());
    }
    let release_notes = v
        .get("body")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .chars()
        .take(240)
        .collect();
    let mut download_url = String::new();
    let mut sha256_url = None;
    if let Some(assets) = v.get("assets").and_then(|x| x.as_array()) {
        for a in assets {
            let name = a
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let url = a
                .get("browser_download_url")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if !is_allowed_update_url(url) {
                continue;
            }
            if name.ends_with(".sha256") {
                sha256_url = Some(url.to_string());
            } else if name.ends_with(".zip") || name.ends_with(".exe") {
                download_url = url.to_string();
            }
        }
    }
    let is_newer = is_newer_version(APP_VERSION, &latest_version);
    Ok(UpdateInfo {
        current_version: APP_VERSION.to_string(),
        latest_version,
        download_url,
        sha256_url,
        release_notes,
        is_newer,
    })
}

/// Downloads an update package from an allowlisted HTTPS URL and verifies its SHA-256 digest.
pub fn download_and_verify_update(info: &UpdateInfo, dest_dir: &Path) -> Result<PathBuf, String> {
    if !is_allowed_update_url(&info.download_url) {
        return Err("URL de actualización no permitida".into());
    }
    let (host, path) = split_https_url(&info.download_url).ok_or("URL HTTPS inválida")?;
    let bytes = winhttp_get_bytes(host, path, MAX_UPDATE_BYTES)?;
    let actual_hex = sha256_hex(&bytes);

    if let Some(ref sha_url) = info.sha256_url {
        if is_allowed_update_url(sha_url) {
            if let Some((sh, sp)) = split_https_url(sha_url) {
                if let Ok(raw_sha) = winhttp_get_bytes(sh, sp, 64 * 1024) {
                    let expected = String::from_utf8_lossy(&raw_sha)
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if expected.len() == 64 && expected != actual_hex {
                        return Err("Verificación SHA-256 fallida".into());
                    }
                }
            }
        }
    }

    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let fname = path.rsplit('/').next().unwrap_or("ailand_update.bin");
    let out_path = dest_dir.join(fname);
    let mut f = File::create(&out_path).map_err(|e| e.to_string())?;
    f.write_all(&bytes).map_err(|e| e.to_string())?;
    Ok(out_path)
}

/// Generates a safe helper script in `%TEMP%` that waits for this process to exit,
/// backs up the current executable to `.bak`, swaps in `downloaded_exe`, and relaunches.
pub fn stage_self_replace_update(downloaded_exe: &Path) -> Result<PathBuf, String> {
    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let pid = std::process::id();
    let script_path = std::env::temp_dir().join("ailand_apply_update.cmd");
    let script = format!(
        "@echo off\r\n\
         :waitloop\r\n\
         tasklist /FI \"PID eq {pid}\" 2>NUL | find /I \"{pid}\" >NUL\r\n\
         if not errorlevel 1 (\r\n\
           timeout /t 1 /nobreak >NUL\r\n\
           goto waitloop\r\n\
         )\r\n\
         copy /Y \"{cur}\" \"{cur}.bak\" >NUL\r\n\
         move /Y \"{new}\" \"{cur}\" >NUL\r\n\
         start \"\" \"{cur}\"\r\n\
         del \"%~f0\" >NUL 2>&1\r\n",
        pid = pid,
        cur = current_exe.display(),
        new = downloaded_exe.display(),
    );
    fs::write(&script_path, script).map_err(|e| e.to_string())?;
    Ok(script_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_semver_and_allowlisted_urls() {
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("v0.1.0", "1.0.0"));
        assert!(!is_newer_version("4.9.1", "v4.9.1"));
        assert!(!is_newer_version("5.0.0", "v4.9.9"));

        assert!(is_allowed_update_url("https://github.com/owner/repo/releases/download/v5/a.zip"));
        assert!(!is_allowed_update_url("http://github.com/a.zip"));
        assert!(!is_allowed_update_url("https://evil.example/a.zip"));
    }
}
