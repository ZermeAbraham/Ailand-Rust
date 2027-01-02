//! Hardened zero-dependency GitHub Releases auto-updater (shared RAII WinHTTP +
//! repo-pinned URL/redirect validation + mandatory SHA-256 + Base64-safe PowerShell self-replace).

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use ailand_core::{base64, ed25519_verify, parse_hex_bytes, parse_json, Sha256Hasher};

use crate::http::{winhttp_get_bytes_validated, winhttp_get_streaming_validated};
pub use crate::updater_stage::stage_self_replace_update;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const GITHUB_API_HOST: &str = "api.github.com";
const GITHUB_REPO: &str = match option_env!("AILAND_GITHUB_REPO") {
    Some(v) => v,
    None => "ZermeAbraham/Ailand-Rust",
};
const RELEASE_PUBKEY_HEX: Option<&str> = option_env!("AILAND_RELEASE_PUBKEY_HEX");
const MAX_JSON_BYTES: usize = 512 * 1024;
const MAX_UPDATE_BYTES: usize = 80 * 1024 * 1024;

const ALLOWED_CDN_HOSTS: &[&str] = &[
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
    pub sig_url: Option<String>,
    pub release_notes: String,
    pub is_newer: bool,
}

/// Returns whether an Ed25519 release public key was embedded at compile time.
pub fn has_embedded_release_pubkey() -> bool {
    RELEASE_PUBKEY_HEX.is_some_and(|hex| parse_hex_bytes::<32>(hex).is_some())
}

fn parse_signature_bytes(sig_raw: &[u8]) -> Option<[u8; 64]> {
    if sig_raw.len() == 64 {
        return sig_raw.try_into().ok();
    }
    let text = std::str::from_utf8(sig_raw).ok()?.trim();
    if let Some(hex_sig) = parse_hex_bytes::<64>(text) {
        return Some(hex_sig);
    }
    let b64_bytes = base64::decode(text)?;
    b64_bytes.as_slice().try_into().ok()
}

/// Verifies a detached Ed25519 signature (raw 64 bytes, 128-char hex, or Base64) over `payload`.
pub fn verify_release_signature(
    pubkey_hex: &str,
    signed_payload: &[u8],
    sig_raw: &[u8],
) -> Result<(), String> {
    let pubkey = parse_hex_bytes::<32>(pubkey_hex)
        .ok_or_else(|| "Clave pública Ed25519 de release inválida".to_string())?;
    let sig = parse_signature_bytes(sig_raw)
        .ok_or_else(|| "Firma Ed25519 inválida (formato no reconocido)".to_string())?;
    if !ed25519_verify(&pubkey, signed_payload, &sig) {
        return Err("Firma Ed25519 del manifiesto SHA-256 rechazada".into());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u32,
    minor: u32,
    patch: u32,
    pre: String,
}

fn parse_semver(tag: &str) -> SemVer {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    let no_build = clean.split('+').next().unwrap_or(clean);
    let (core, pre) = match no_build.split_once('-') {
        Some((c, p)) => (c, p.to_ascii_lowercase()),
        None => (no_build, String::new()),
    };
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    SemVer { major, minor, patch, pre }
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let cur = parse_semver(current);
    let lat = parse_semver(latest);
    if (lat.major, lat.minor, lat.patch) != (cur.major, cur.minor, cur.patch) {
        return (lat.major, lat.minor, lat.patch) > (cur.major, cur.minor, cur.patch);
    }
    // SemVer 2.0: a release (empty pre) is strictly newer than any prerelease of the same version.
    match (cur.pre.is_empty(), lat.pre.is_empty()) {
        (false, true) => true,
        (true, false) => false,
        (true, true) => false,
        (false, false) => lat.pre > cur.pre,
    }
}

fn has_suspicious_url_chars(url: &str) -> bool {
    if url.bytes().any(|b| b <= 0x20 || b == 0x7F || b == b'\\' || b == b'@') {
        return true;
    }
    let low = url.to_ascii_lowercase();
    low.contains("..") || low.contains("%2e") || low.contains("%2f") || low.contains("%5c")
}

/// Validates initial HTTPS update URLs: strictly pinned to `GITHUB_REPO` (never bare CDN hosts).
pub fn is_allowed_update_url(url: &str) -> bool {
    if has_suspicious_url_chars(url) {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let (host_raw, path_raw) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => return false,
    };
    let host = host_raw.to_ascii_lowercase();
    let repo_low = GITHUB_REPO.to_ascii_lowercase();
    let path_low = path_raw.to_ascii_lowercase();

    if host == "github.com" {
        return path_low.starts_with(&format!("/{repo_low}/"));
    }
    if host == "api.github.com" {
        return path_low.starts_with(&format!("/repos/{repo_low}/"));
    }
    false
}

/// Validates redirect hops originating from a repo-pinned initial URL (adds GitHub release CDNs).
pub fn is_allowed_redirect_url(url: &str) -> bool {
    if is_allowed_update_url(url) {
        return true;
    }
    if has_suspicious_url_chars(url) {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let Some(idx) = rest.find('/') else {
        return false;
    };
    let host = rest[..idx].to_ascii_lowercase();
    ALLOWED_CDN_HOSTS.iter().any(|h| *h == host)
}

fn match_expected_sha256(raw_sha: &[u8], asset_name: &str) -> Result<String, String> {
    let text = String::from_utf8_lossy(raw_sha);
    let asset_low = asset_name.to_ascii_lowercase();
    let mut fallback: Option<String> = None;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash_raw) = parts.next() else {
            continue;
        };
        let hash = hash_raw.to_ascii_lowercase();
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if let Some(fname) = parts.next() {
            let clean = fname.trim_start_matches('*').rsplit(['/', '\\']).next().unwrap_or(fname);
            if !asset_low.is_empty() && clean.to_ascii_lowercase() == asset_low {
                return Ok(hash);
            }
        } else if fallback.is_none() {
            fallback = Some(hash);
        }
    }
    fallback.ok_or_else(|| "Archivo SHA-256 inválido o no coincide con el ejecutable".into())
}

/// Checks GitHub Releases for a newer version of Ailand (called strictly on demand).
pub fn check_github_release() -> Result<UpdateInfo, String> {
    let url = format!("https://{GITHUB_API_HOST}/repos/{GITHUB_REPO}/releases/latest");
    if !is_allowed_update_url(&url) {
        return Err("URL de release no permitida".into());
    }
    let raw = winhttp_get_bytes_validated(
        &url,
        Some("Accept: application/vnd.github+json\r\n"),
        6_000,
        MAX_JSON_BYTES,
        is_allowed_redirect_url,
    )
    .map_err(|e| {
        if e.contains("(404)") {
            "Aún no hay releases publicados en GitHub".to_string()
        } else {
            e
        }
    })?;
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
    let mut download_name = String::new();
    let mut sha_assets: Vec<(String, String)> = Vec::new();
    let mut sig_assets: Vec<(String, String)> = Vec::new();
    if let Some(assets) = v.get("assets").and_then(|x| x.as_array()) {
        for a in assets {
            let name = a
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let a_url = a
                .get("browser_download_url")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if !is_allowed_update_url(a_url) {
                continue;
            }
            if name.ends_with(".sha256") {
                sha_assets.push((name, a_url.to_string()));
            } else if name.ends_with(".sig") {
                sig_assets.push((name, a_url.to_string()));
            } else if name.ends_with(".exe") || (download_url.is_empty() && name.ends_with(".zip")) {
                download_url = a_url.to_string();
                download_name = name;
            }
        }
    }
    let exact_sha_name = format!("{download_name}.sha256");
    let sha_match = sha_assets
        .iter()
        .find(|(n, _)| !download_name.is_empty() && n == &exact_sha_name)
        .or_else(|| sha_assets.first());
    let sha256_url = sha_match.map(|(_, u)| u.clone());
    let exact_sig_sha = sha_match.map(|(n, _)| format!("{n}.sig")).unwrap_or_default();
    let exact_sig_bin = format!("{download_name}.sig");
    let sig_url = sig_assets
        .iter()
        .find(|(n, _)| !exact_sig_sha.is_empty() && n == &exact_sig_sha)
        .or_else(|| sig_assets.iter().find(|(n, _)| !download_name.is_empty() && n == &exact_sig_bin))
        .map(|(_, u)| u.clone());

    let is_newer = is_newer_version(APP_VERSION, &latest_version);
    Ok(UpdateInfo {
        current_version: APP_VERSION.to_string(),
        latest_version,
        download_url,
        sha256_url,
        sig_url,
        release_notes,
        is_newer,
    })
}

/// Downloads an update package from a repo-pinned HTTPS URL, verifies mandatory SHA-256,
/// rejects downgrades, and verifies Ed25519 signature when `AILAND_RELEASE_PUBKEY_HEX` is set.
pub fn download_and_verify_update(info: &UpdateInfo, dest_dir: &Path) -> Result<PathBuf, String> {
    download_and_verify_update_with_pubkey(info, dest_dir, RELEASE_PUBKEY_HEX)
}

/// Same as [`download_and_verify_update`] with an explicit optional Ed25519 public key (hex).
pub fn download_and_verify_update_with_pubkey(
    info: &UpdateInfo,
    dest_dir: &Path,
    pubkey_hex: Option<&str>,
) -> Result<PathBuf, String> {
    if !is_allowed_update_url(&info.download_url) {
        return Err("URL de actualización no permitida".into());
    }
    if !is_newer_version(APP_VERSION, &info.latest_version) {
        return Err("La versión destino no es más reciente que la instalada".into());
    }
    let sha_url = info
        .sha256_url
        .as_deref()
        .filter(|u| !u.is_empty())
        .ok_or_else(|| "El release no incluye archivo .sha256 obligatorio".to_string())?;
    if !is_allowed_update_url(sha_url) {
        return Err("URL de hash SHA-256 no permitida".into());
    }
    let sig_url = if pubkey_hex.is_some() {
        let su = info
            .sig_url
            .as_deref()
            .filter(|u| !u.is_empty())
            .ok_or_else(|| "El release no incluye firma Ed25519 (.sig) obligatoria".to_string())?;
        if !is_allowed_update_url(su) {
            return Err("URL de firma Ed25519 no permitida".into());
        }
        Some(su)
    } else {
        None
    };

    let fname = info
        .download_url
        .rsplit('/')
        .next()
        .and_then(|n| n.split('?').next())
        .filter(|n| !n.is_empty() && !n.contains(".."))
        .unwrap_or("ailand_update.bin");

    let raw_sha =
        winhttp_get_bytes_validated(sha_url, None, 6_000, 64 * 1024, is_allowed_redirect_url)?;
    if let (Some(pk_hex), Some(su)) = (pubkey_hex, sig_url) {
        let raw_sig =
            winhttp_get_bytes_validated(su, None, 6_000, 4 * 1024, is_allowed_redirect_url)?;
        verify_release_signature(pk_hex, &raw_sha, &raw_sig)?;
    }
    let expected = match_expected_sha256(&raw_sha, fname)?;

    fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let out_path = dest_dir.join(fname);
    let tmp_path = dest_dir.join(format!("{fname}.part"));
    let _ = fs::remove_file(&tmp_path);

    let mut hasher = Sha256Hasher::new();
    let dl_res = (|| -> Result<(), String> {
        let f = File::create(&tmp_path).map_err(|e| e.to_string())?;
        let mut writer = BufWriter::with_capacity(32 * 1024, f);
        winhttp_get_streaming_validated(
            &info.download_url,
            None,
            15_000,
            MAX_UPDATE_BYTES,
            is_allowed_redirect_url,
            |chunk| {
                hasher.update(chunk);
                writer.write_all(chunk).map_err(|e| e.to_string())
            },
        )?;
        writer.flush().map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(err) = dl_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    let actual_hex = hasher.finalize_hex();
    if actual_hex != expected {
        let _ = fs::remove_file(&tmp_path);
        return Err("Verificación SHA-256 fallida (archivo alterado o corrupto)".into());
    }
    let _ = fs::remove_file(&out_path);
    fs::rename(&tmp_path, &out_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        e.to_string()
    })?;
    Ok(out_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_semver_repo_pinned_urls_and_mandatory_sha256() {
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("v0.1.0", "1.0.0"));
        assert!(is_newer_version("5.0.0-beta.1", "5.0.0"));
        assert!(is_newer_version("5.0.0", "5.0.1+build.12"));
        assert!(!is_newer_version("5.0.0", "5.0.0-beta.1"));
        assert!(!is_newer_version("4.9.1", "v4.9.1"));
        assert!(!is_newer_version("5.0.0", "v4.9.9"));

        let pinned = format!("https://github.com/{GITHUB_REPO}/releases/download/v5/a.exe");
        assert!(is_allowed_update_url(&pinned));
        assert!(!is_allowed_update_url(&format!(
            "https://github.com/{GITHUB_REPO}/../../attacker/evil/releases/download/v5/a.exe"
        )));
        assert!(!is_allowed_update_url("https://objects.githubusercontent.com/attacker/a.exe"));
        assert!(is_allowed_redirect_url("https://objects.githubusercontent.com/github-production-release-asset-123/a.exe"));
        assert!(!is_allowed_redirect_url("https://objects.githubusercontent.com/foo/../bar"));
        assert!(!is_allowed_update_url("https://github.com/other-user/evil/releases/download/v5/a.exe"));
        assert!(!is_allowed_update_url("http://github.com/a.exe"));
        assert!(!is_allowed_update_url("https://evil.example/a.exe"));

        // Downgrade must be rejected even with a valid URL & SHA-256 URL.
        let downgrade = UpdateInfo {
            current_version: APP_VERSION.into(),
            latest_version: "1.0.0".into(),
            download_url: pinned.clone(),
            sha256_url: Some(format!("{pinned}.sha256")),
            sig_url: None,
            release_notes: String::new(),
            is_newer: false,
        };
        assert!(download_and_verify_update(&downgrade, Path::new(".")).is_err());

        let missing_sha = UpdateInfo {
            current_version: "5.0.0".into(),
            latest_version: "9.9.9".into(),
            download_url: pinned.clone(),
            sha256_url: None,
            sig_url: None,
            release_notes: String::new(),
            is_newer: true,
        };
        assert!(download_and_verify_update(&missing_sha, Path::new(".")).is_err());

        // When a release Ed25519 pubkey is configured, missing .sig must be rejected.
        let pk_hex = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
        let missing_sig = UpdateInfo {
            current_version: "5.0.0".into(),
            latest_version: "9.9.9".into(),
            download_url: pinned.clone(),
            sha256_url: Some(format!("{pinned}.sha256")),
            sig_url: None,
            release_notes: String::new(),
            is_newer: true,
        };
        assert!(download_and_verify_update_with_pubkey(&missing_sig, Path::new("."), Some(pk_hex)).is_err());

        let valid_sig = b"e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b";
        assert!(verify_release_signature(pk_hex, b"", valid_sig).is_ok());
        assert!(verify_release_signature(pk_hex, b"tampered", valid_sig).is_err());
        assert!(stage_self_replace_update(Path::new("release.zip")).is_err());
    }

    #[test]
    fn stages_script_safely_with_unicode_smart_quote_path() {
        let dir = std::env::temp_dir().join(format!("ailand_upd_test\u{2019}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let fake_exe = dir.join("ailand\u{2019}s.exe");
        fs::write(&fake_exe, b"MZfake").unwrap();

        let script = stage_self_replace_update(&fake_exe).expect("stage script");
        let content = fs::read_to_string(&script).unwrap();
        assert!(!content.contains("ailand\u{2019}s.exe"));
        assert!(content.contains("FromBase64String('"));
        assert!(content.contains("Get-FileHash -LiteralPath $new -Algorithm SHA256"));

        let _ = fs::remove_file(&script);
        let _ = fs::remove_dir_all(&dir);
    }
}
