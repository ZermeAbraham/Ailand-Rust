//! Native Bitwarden / Vaultwarden REST protocol client built on `crate::http_client`.

use ailand_core::json::{json_escape, parse_json, JsonValue};

use crate::cipher::KdfConfig;
use crate::http_client::winhttp_request;
use crate::secret::SecretString;
use crate::VaultError;

const MAX_API_BYTES: usize = 8 * 1024 * 1024;
const MAX_SYNC_BYTES: usize = 24 * 1024 * 1024;
const BITWARDEN_CLIENT_VERSION: &str = "2026.11.2";
const MAX_AUTH_DETAIL_CHARS: usize = 128;

/// Resolved identity and API base endpoints for Bitwarden cloud or self-hosted Vaultwarden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerEndpoints {
    pub identity_url: String,
    pub api_url: String,
}

impl ServerEndpoints {
    pub fn from_base_url(raw: &str) -> Result<Self, VaultError> {
        let mut s = raw.trim().trim_end_matches('/').to_string();
        if s.is_empty() {
            s = String::from("https://vault.bitwarden.com");
        } else if !s.starts_with("https://") && !s.starts_with("http://") {
            s = format!("https://{s}");
        }
        let lower = s.to_ascii_lowercase();
        let allow_http =
            lower.starts_with("http://127.0.0.1") || lower.starts_with("http://localhost");
        if lower.starts_with("http://") && !allow_http {
            return Err(VaultError::Protocol("Use HTTPS for Bitwarden / Vaultwarden"));
        }
        if lower == "https://vault.bitwarden.com" || lower == "https://bitwarden.com" {
            return Ok(Self {
                identity_url: String::from("https://identity.bitwarden.com"),
                api_url: String::from("https://api.bitwarden.com"),
            });
        }
        if lower == "https://vault.bitwarden.eu" || lower == "https://bitwarden.eu" {
            return Ok(Self {
                identity_url: String::from("https://identity.bitwarden.eu"),
                api_url: String::from("https://api.bitwarden.eu"),
            });
        }
        Ok(Self {
            identity_url: format!("{s}/identity"),
            api_url: format!("{s}/api"),
        })
    }
}

/// Successful authentication payload from `/identity/connect/token`.
pub struct LoginResponse {
    pub access_token: SecretString,
    pub refresh_token: Option<SecretString>,
    pub protected_key: String,
    pub kdf: Option<KdfConfig>,
    pub kdf_salt: Option<String>,
}

/// Successful API key authentication payload from `/identity/connect/token`.
pub struct ApiKeyLoginResponse {
    pub access_token: SecretString,
    pub protected_key: Option<String>,
    pub kdf: Option<KdfConfig>,
    pub kdf_salt: Option<String>,
}

/// Optional second verification step sent alongside password grant.
pub enum LoginSecondStep<'a> {
    None,
    TwoFactor { code: &'a str, provider: u8 },
    NewDeviceOtp(&'a str),
}

/// Result of attempting password login.
pub enum LoginOutcome {
    Authenticated(LoginResponse),
    TwoFactorRequired { providers: Vec<u8> },
    NewDeviceVerificationRequired,
}

fn base64url_no_pad(bytes: &[u8]) -> String {
    let mut s = ailand_core::base64::encode(bytes);
    s.retain(|c| c != '=');
    // Safe: Base64 output is pure ASCII.
    let raw = unsafe { s.as_bytes_mut() };
    for b in raw {
        match *b {
            b'+' => *b = b'-',
            b'/' => *b = b'_',
            _ => {}
        }
    }
    s
}

fn sanitize_detail(raw: &str) -> String {
    raw.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_AUTH_DETAIL_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

fn normalize_email(email: &str) -> String {
    email.trim().to_ascii_lowercase()
}

fn strip_whitespace(code: &str) -> String {
    code.chars().filter(|c| !c.is_whitespace()).collect()
}

fn parse_two_factor_providers(json: &JsonValue) -> Vec<u8> {
    if let Some(arr) = json.get("TwoFactorProviders").and_then(JsonValue::as_array) {
        let providers: Vec<u8> = arr
            .iter()
            .filter_map(|v| {
                v.as_str()
                    .and_then(|s| s.parse::<u8>().ok())
                    .or_else(|| v.as_i64().and_then(|n| u8::try_from(n).ok()))
            })
            .collect();
        if !providers.is_empty() {
            return providers;
        }
    }
    if let Some(JsonValue::Object(entries)) = json.get("TwoFactorProviders2") {
        let mut providers: Vec<u8> = entries
            .iter()
            .filter_map(|(k, _)| k.parse::<u8>().ok())
            .collect();
        providers.sort_unstable();
        providers.dedup();
        if !providers.is_empty() {
            return providers;
        }
    }
    Vec::new()
}

fn parse_login_error(json: &JsonValue) -> Result<LoginOutcome, VaultError> {
    let providers = parse_two_factor_providers(json);
    if !providers.is_empty() {
        return Ok(LoginOutcome::TwoFactorRequired { providers });
    }

    let err_code = json.get("error").and_then(JsonValue::as_str).unwrap_or("");
    let err_desc = json.get("error_description").and_then(JsonValue::as_str).unwrap_or("");
    let model_msg = json
        .get("ErrorModel")
        .and_then(|m| m.get("Message"))
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let lower_msg = json.get("message").and_then(JsonValue::as_str).unwrap_or("");

    if err_code.eq_ignore_ascii_case("device_error")
        || err_desc.to_ascii_lowercase().contains("new device")
        || model_msg.to_ascii_lowercase().contains("new device")
        || lower_msg.to_ascii_lowercase().contains("new device")
    {
        return Ok(LoginOutcome::NewDeviceVerificationRequired);
    }

    if json.get("HCaptcha_SiteKey").is_some()
        || json
            .get("ErrorModel")
            .and_then(|m| m.get("Message"))
            .and_then(JsonValue::as_str)
            .is_some_and(|m| m.to_ascii_lowercase().contains("captcha"))
    {
        return Err(VaultError::Auth(
            "Bitwarden exige captcha: activa 2FA o usa app oficial primero",
        ));
    }

    let validation_detail = json.get("validationErrors").and_then(|ve| match ve {
        JsonValue::Object(entries) => entries.iter().find_map(|(field, val)| {
            let msg = match val {
                JsonValue::Array(arr) => arr.iter().find_map(JsonValue::as_str),
                JsonValue::String(s) => Some(s.as_str()),
                _ => None,
            }?;
            let msg_trim = msg.trim();
            (!msg_trim.is_empty()).then(|| format!("{field}: {msg_trim}"))
        }),
        _ => None,
    });

    let detail = if !model_msg.trim().is_empty() {
        sanitize_detail(model_msg)
    } else if let Some(vd) = validation_detail {
        sanitize_detail(&vd)
    } else if !lower_msg.trim().is_empty() {
        sanitize_detail(lower_msg)
    } else if !err_desc.trim().is_empty() {
        sanitize_detail(err_desc)
    } else if !err_code.trim().is_empty() {
        sanitize_detail(err_code)
    } else {
        String::new()
    };
    if !detail.is_empty() {
        Err(VaultError::AuthDetail(detail))
    } else {
        Err(VaultError::Auth("Invalid email, password, or 2FA code"))
    }
}

fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

pub(crate) fn parse_kdf_from_json(v: &JsonValue) -> KdfConfig {
    let kdf_type = v
        .get("kdf")
        .or_else(|| v.get("Kdf"))
        .or_else(|| v.get("kdfType"))
        .or_else(|| v.get("KdfType"))
        .and_then(JsonValue::as_i64)
        .unwrap_or(0);
    let iterations = v
        .get("kdfIterations")
        .or_else(|| v.get("KdfIterations"))
        .or_else(|| v.get("iterations"))
        .or_else(|| v.get("Iterations"))
        .and_then(JsonValue::as_i64)
        .unwrap_or(600_000)
        .max(1) as u32;
    if kdf_type == 1 {
        let memory_mb = v
            .get("kdfMemory")
            .or_else(|| v.get("KdfMemory"))
            .or_else(|| v.get("memory"))
            .or_else(|| v.get("Memory"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(64)
            .clamp(15, 1024) as u32;
        let parallelism = v
            .get("kdfParallelism")
            .or_else(|| v.get("KdfParallelism"))
            .or_else(|| v.get("parallelism"))
            .or_else(|| v.get("Parallelism"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(4)
            .clamp(1, 16) as u32;
        KdfConfig::Argon2id { iterations, memory_mb, parallelism }
    } else {
        KdfConfig::Pbkdf2Sha256 { iterations }
    }
}

/// Extracts `(salt, kdf, masterKeyWrappedUserKey)` from `UserDecryptionOptions.MasterPasswordUnlock`
/// (supports both PascalCase from `/connect/token` and camelCase from `/api/sync`).
pub(crate) fn parse_master_password_unlock(
    root: &JsonValue,
) -> (Option<String>, Option<KdfConfig>, Option<String>) {
    let Some(udo) = root
        .get("UserDecryptionOptions")
        .or_else(|| root.get("userDecryptionOptions"))
    else {
        return (None, None, None);
    };
    let Some(mpu) = udo
        .get("MasterPasswordUnlock")
        .or_else(|| udo.get("masterPasswordUnlock"))
    else {
        return (None, None, None);
    };
    let salt = mpu
        .get("salt")
        .or_else(|| mpu.get("Salt"))
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let kdf = mpu
        .get("kdf")
        .or_else(|| mpu.get("Kdf"))
        .filter(|v| matches!(v, JsonValue::Object(_)))
        .map(parse_kdf_from_json);
    let wrapped_user_key = mpu
        .get("masterKeyWrappedUserKey")
        .or_else(|| mpu.get("MasterKeyWrappedUserKey"))
        .and_then(JsonValue::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from);
    (salt, kdf, wrapped_user_key)
}

pub fn prelogin(endpoints: &ServerEndpoints, email: &str) -> Result<KdfConfig, VaultError> {
    let url = format!("{}/accounts/prelogin", endpoints.identity_url);
    let email_lower = normalize_email(email);
    let body = format!(r#"{{"email":"{}"}}"#, json_escape(&email_lower));
    let headers = format!(
        "Content-Type: application/json\r\nAccept: application/json\r\nBitwarden-Client-Name: desktop\r\nBitwarden-Client-Version: {BITWARDEN_CLIENT_VERSION}\r\nDevice-Type: 6\r\n"
    );
    let (status, bytes) = winhttp_request(
        "POST",
        &url,
        &headers,
        Some(body.as_bytes()),
        MAX_API_BYTES,
    )?;
    if !(200..300).contains(&status) {
        return Err(VaultError::AuthDetail(format!(
            "Prelogin falló (HTTP {status}) — verifica servidor y correo"
        )));
    }
    let text = bytes.into_secret_string().ok_or(VaultError::Protocol("Invalid UTF-8"))?;
    let json = parse_json(text.expose())
        .ok_or(VaultError::Protocol("Respuesta prelogin no es JSON válido"))?;
    Ok(parse_kdf_from_json(&json))
}

pub fn send_two_factor_email(
    endpoints: &ServerEndpoints,
    email: &str,
    hashed_password: &SecretString,
    device_id: &str,
) -> Result<(), VaultError> {
    let url = format!("{}/two-factor/send-email-login", endpoints.api_url);
    let email_lower = normalize_email(email);
    let headers = format!(
        "Content-Type: application/json\r\nAccept: application/json\r\nBitwarden-Client-Name: desktop\r\nBitwarden-Client-Version: {BITWARDEN_CLIENT_VERSION}\r\nDevice-Type: 6\r\nDevice-Identifier: {device_id}\r\n"
    );
    let mut body_secret = SecretString::new(format!(
        r#"{{"email":"{}","masterPasswordHash":"{}"}}"#,
        json_escape(&email_lower),
        json_escape(hashed_password.expose()),
    ));
    let resp = winhttp_request(
        "POST",
        &url,
        &headers,
        Some(body_secret.as_bytes()),
        MAX_API_BYTES,
    );
    body_secret.clear();
    let (status, bytes) = resp?;
    if (200..300).contains(&status) {
        return Ok(());
    }
    if let Some(text) = bytes.into_secret_string() {
        if let Some(json) = parse_json(text.expose()) {
            let _ = parse_login_error(&json)?;
        }
    }
    Err(VaultError::AuthDetail(format!(
        "No se pudo enviar código 2FA por correo (HTTP {status})"
    )))
}

pub fn login(
    endpoints: &ServerEndpoints,
    email: &str,
    hashed_password: &SecretString,
    device_id: &str,
    second_step: LoginSecondStep<'_>,
) -> Result<LoginOutcome, VaultError> {
    let url = format!("{}/connect/token", endpoints.identity_url);
    let email_lower = normalize_email(email);
    let auth_email = base64url_no_pad(email_lower.as_bytes());
    let headers = format!(
        "Content-Type: application/x-www-form-urlencoded\r\nAccept: application/json\r\nAuth-Email: {auth_email}\r\nBitwarden-Client-Name: desktop\r\nBitwarden-Client-Version: {BITWARDEN_CLIENT_VERSION}\r\nDevice-Type: 6\r\nDevice-Identifier: {device_id}\r\n"
    );
    let mut form = format!(
        "grant_type=password&username={}&password={}&scope=api%20offline_access&client_id=desktop&deviceType=6&deviceIdentifier={}&deviceName=AilandNative",
        form_encode(&email_lower),
        form_encode(hashed_password.expose()),
        form_encode(device_id),
    );
    match second_step {
        LoginSecondStep::None => {}
        LoginSecondStep::TwoFactor { code, provider } => {
            let cleaned = strip_whitespace(code);
            if !cleaned.is_empty() {
                form.push_str(&format!(
                    "&twoFactorToken={}&twoFactorProvider={}&twoFactorRemember=1",
                    form_encode(&cleaned),
                    provider
                ));
            }
        }
        LoginSecondStep::NewDeviceOtp(code) => {
            let cleaned = strip_whitespace(code);
            if !cleaned.is_empty() {
                form.push_str(&format!("&newDeviceOtp={}", form_encode(&cleaned)));
            }
        }
    }
    let mut form_secret = SecretString::new(form);
    let resp = winhttp_request(
        "POST",
        &url,
        &headers,
        Some(form_secret.as_bytes()),
        MAX_API_BYTES,
    );
    form_secret.clear();
    let (status, bytes) = resp?;
    let text = bytes.into_secret_string().ok_or(VaultError::Protocol("Invalid UTF-8"))?;
    let json = match parse_json(text.expose()) {
        Some(j) => j,
        None => {
            if !(200..300).contains(&status) {
                return Err(VaultError::AuthDetail(format!(
                    "HTTP {status} — respuesta no JSON del servidor"
                )));
            }
            return Err(VaultError::Protocol("Invalid login JSON"));
        }
    };

    if !(200..300).contains(&status) {
        return parse_login_error(&json);
    }

    let access = json
        .get("access_token")
        .and_then(JsonValue::as_str)
        .ok_or(VaultError::Protocol("Login response missing access_token"))?;
    let (mpu_salt, mpu_kdf, mpu_key) = parse_master_password_unlock(&json);
    let key = json
        .get("Key")
        .or_else(|| json.get("key"))
        .and_then(JsonValue::as_str)
        .map(String::from)
        .or(mpu_key)
        .ok_or(VaultError::Protocol("Login response missing protected Key"))?;
    let refresh = json
        .get("refresh_token")
        .and_then(JsonValue::as_str)
        .map(SecretString::from_str_copy);
    let kdf = json
        .get("Kdf")
        .or_else(|| json.get("kdf"))
        .map(|_| parse_kdf_from_json(&json))
        .or(mpu_kdf);

    Ok(LoginOutcome::Authenticated(LoginResponse {
        access_token: SecretString::from_str_copy(access),
        refresh_token: refresh,
        protected_key: key,
        kdf,
        kdf_salt: mpu_salt,
    }))
}

pub fn login_with_api_key(
    endpoints: &ServerEndpoints,
    client_id: &str,
    client_secret: &SecretString,
    device_id: &str,
) -> Result<ApiKeyLoginResponse, VaultError> {
    let url = format!("{}/connect/token", endpoints.identity_url);
    let headers = format!(
        "Content-Type: application/x-www-form-urlencoded\r\nAccept: application/json\r\nBitwarden-Client-Name: desktop\r\nBitwarden-Client-Version: {BITWARDEN_CLIENT_VERSION}\r\nDevice-Type: 6\r\nDevice-Identifier: {device_id}\r\n"
    );
    let mut form_secret = SecretString::new(format!(
        "grant_type=client_credentials&scope=api&client_id={}&client_secret={}&deviceType=6&deviceIdentifier={}&deviceName=AilandNative",
        form_encode(client_id.trim()),
        form_encode(client_secret.expose().trim()),
        form_encode(device_id),
    ));
    let resp = winhttp_request(
        "POST",
        &url,
        &headers,
        Some(form_secret.as_bytes()),
        MAX_API_BYTES,
    );
    form_secret.clear();
    let (status, bytes) = resp?;
    let text = bytes.into_secret_string().ok_or(VaultError::Protocol("Invalid UTF-8"))?;
    let json = match parse_json(text.expose()) {
        Some(j) => j,
        None => {
            if !(200..300).contains(&status) {
                return Err(VaultError::AuthDetail(format!(
                    "HTTP {status} — API Key inválida o servidor incorrecto"
                )));
            }
            return Err(VaultError::Protocol("Invalid API key login JSON"));
        }
    };
    if !(200..300).contains(&status) {
        return match parse_login_error(&json) {
            Err(e) => Err(e),
            Ok(_) => Err(VaultError::AuthDetail(format!(
                "HTTP {status} — API Key inválida o servidor incorrecto"
            ))),
        };
    }
    let access = json
        .get("access_token")
        .and_then(JsonValue::as_str)
        .ok_or(VaultError::Protocol("API key response missing access_token"))?;
    let (mpu_salt, mpu_kdf, mpu_key) = parse_master_password_unlock(&json);
    let protected_key = json
        .get("Key")
        .or_else(|| json.get("key"))
        .and_then(JsonValue::as_str)
        .map(String::from)
        .or(mpu_key);
    let kdf = json
        .get("Kdf")
        .or_else(|| json.get("kdf"))
        .map(|_| parse_kdf_from_json(&json))
        .or(mpu_kdf);
    Ok(ApiKeyLoginResponse {
        access_token: SecretString::from_str_copy(access),
        protected_key,
        kdf,
        kdf_salt: mpu_salt,
    })
}

pub fn refresh_access_token(
    endpoints: &ServerEndpoints,
    refresh_token: &SecretString,
) -> Result<(SecretString, Option<SecretString>), VaultError> {
    let url = format!("{}/connect/token", endpoints.identity_url);
    let headers = format!(
        "Content-Type: application/x-www-form-urlencoded\r\nAccept: application/json\r\nBitwarden-Client-Name: desktop\r\nBitwarden-Client-Version: {BITWARDEN_CLIENT_VERSION}\r\nDevice-Type: 6\r\n"
    );
    let mut form = SecretString::new(format!(
        "grant_type=refresh_token&client_id=desktop&refresh_token={}",
        form_encode(refresh_token.expose())
    ));
    let resp = winhttp_request(
        "POST",
        &url,
        &headers,
        Some(form.as_bytes()),
        MAX_API_BYTES,
    );
    form.clear();
    let (status, bytes) = resp?;
    if !(200..300).contains(&status) {
        return Err(VaultError::Auth("Session refresh expired"));
    }
    let text = bytes.into_secret_string().ok_or(VaultError::Protocol("Invalid UTF-8"))?;
    let json = parse_json(text.expose()).ok_or(VaultError::Protocol("Invalid refresh JSON"))?;
    let access = json
        .get("access_token")
        .and_then(JsonValue::as_str)
        .ok_or(VaultError::Protocol("Refresh missing access_token"))?;
    let new_refresh = json
        .get("refresh_token")
        .and_then(JsonValue::as_str)
        .map(SecretString::from_str_copy);
    Ok((SecretString::from_str_copy(access), new_refresh))
}

fn auth_header(token: &SecretString, json_content: bool) -> SecretString {
    if json_content {
        SecretString::new(format!(
            "Authorization: Bearer {}\r\nContent-Type: application/json\r\nAccept: application/json\r\nBitwarden-Client-Name: desktop\r\nBitwarden-Client-Version: {BITWARDEN_CLIENT_VERSION}\r\nDevice-Type: 6\r\n",
            token.expose()
        ))
    } else {
        SecretString::new(format!(
            "Authorization: Bearer {}\r\nAccept: application/json\r\nBitwarden-Client-Name: desktop\r\nBitwarden-Client-Version: {BITWARDEN_CLIENT_VERSION}\r\nDevice-Type: 6\r\n",
            token.expose()
        ))
    }
}

/// Downloads the encrypted Bitwarden `/api/sync` JSON payload (never decrypted on disk).
pub fn sync_raw(
    endpoints: &ServerEndpoints,
    access_token: &SecretString,
) -> Result<String, VaultError> {
    let url = format!("{}/sync?excludeDomains=true", endpoints.api_url);
    let mut hdr = auth_header(access_token, false);
    let resp = winhttp_request("GET", &url, hdr.expose(), None, MAX_SYNC_BYTES);
    hdr.clear();
    let (status, bytes) = resp?;
    if status == 401 {
        return Err(VaultError::Auth("Access token expired"));
    }
    if !(200..300).contains(&status) {
        return Err(VaultError::Network("Vault sync failed"));
    }
    String::from_utf8(bytes.expose().to_vec())
        .map_err(|_| VaultError::Protocol("Sync JSON not UTF-8"))
}

pub fn create_cipher(
    endpoints: &ServerEndpoints,
    access_token: &SecretString,
    cipher_json: &SecretString,
) -> Result<String, VaultError> {
    let url = format!("{}/ciphers", endpoints.api_url);
    let mut hdr = auth_header(access_token, true);
    let resp =
        winhttp_request("POST", &url, hdr.expose(), Some(cipher_json.as_bytes()), MAX_API_BYTES);
    hdr.clear();
    let (status, bytes) = resp?;
    if !(200..300).contains(&status) {
        return Err(VaultError::Network("Failed to create vault item"));
    }
    String::from_utf8(bytes.expose().to_vec()).map_err(|_| VaultError::Protocol("Invalid UTF-8"))
}

pub fn update_cipher(
    endpoints: &ServerEndpoints,
    access_token: &SecretString,
    cipher_id: &str,
    cipher_json: &SecretString,
) -> Result<(), VaultError> {
    let url = format!("{}/ciphers/{}", endpoints.api_url, form_encode(cipher_id));
    let mut hdr = auth_header(access_token, true);
    let resp =
        winhttp_request("PUT", &url, hdr.expose(), Some(cipher_json.as_bytes()), MAX_API_BYTES);
    hdr.clear();
    let (status, _bytes) = resp?;
    if !(200..300).contains(&status) {
        return Err(VaultError::Network("Failed to update vault item"));
    }
    Ok(())
}

pub fn soft_delete_cipher(
    endpoints: &ServerEndpoints,
    access_token: &SecretString,
    cipher_id: &str,
) -> Result<(), VaultError> {
    let url = format!("{}/ciphers/{}/delete", endpoints.api_url, form_encode(cipher_id));
    let mut hdr = auth_header(access_token, false);
    let resp = winhttp_request("PUT", &url, hdr.expose(), None, MAX_API_BYTES);
    hdr.clear();
    let (status, _bytes) = resp?;
    if !(200..300).contains(&status) {
        return Err(VaultError::Network("Failed to delete vault item"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_cloud_eu_and_self_hosted_endpoints() {
        let us = ServerEndpoints::from_base_url("https://vault.bitwarden.com/").unwrap();
        assert_eq!(us.identity_url, "https://identity.bitwarden.com");
        assert_eq!(us.api_url, "https://api.bitwarden.com");

        let eu = ServerEndpoints::from_base_url("vault.bitwarden.eu").unwrap();
        assert_eq!(eu.identity_url, "https://identity.bitwarden.eu");
        assert_eq!(eu.api_url, "https://api.bitwarden.eu");

        let vw = ServerEndpoints::from_base_url("https://vw.mydomain.org/").unwrap();
        assert_eq!(vw.identity_url, "https://vw.mydomain.org/identity");
        assert_eq!(vw.api_url, "https://vw.mydomain.org/api");

        assert!(ServerEndpoints::from_base_url("http://insecure.example.com").is_err());
        assert!(ServerEndpoints::from_base_url("http://127.0.0.1:8080").is_ok());
    }

    #[test]
    fn base64url_no_pad_encodes_auth_email_header() {
        assert_eq!(base64url_no_pad(b"user@example.com"), "dXNlckBleGFtcGxlLmNvbQ");
        // Verify URL-safe substitution and padding stripping on bytes producing '+', '/', '='.
        assert_eq!(base64url_no_pad(&[0xfb, 0xff]), "-_8");
        assert_eq!(base64url_no_pad(&[0xfb]), "-w");
    }

    #[test]
    fn parse_login_error_handles_new_device_2fa_captcha_and_detail() {
        let two_fa = parse_json(r#"{"TwoFactorProviders":["1","0"],"error":"invalid_grant"}"#).unwrap();
        match parse_login_error(&two_fa) {
            Ok(LoginOutcome::TwoFactorRequired { providers }) => assert_eq!(providers, vec![1, 0]),
            _ => panic!("expected TwoFactorRequired"),
        }

        let new_dev = parse_json(
            r#"{"error":"device_error","error_description":"new device verification required"}"#,
        )
        .unwrap();
        assert!(matches!(parse_login_error(&new_dev), Ok(LoginOutcome::NewDeviceVerificationRequired)));

        let new_dev_msg = parse_json(
            r#"{"error":"invalid_grant","ErrorModel":{"Message":"New device verification required."}}"#,
        )
        .unwrap();
        assert!(matches!(
            parse_login_error(&new_dev_msg),
            Ok(LoginOutcome::NewDeviceVerificationRequired)
        ));

        let captcha = parse_json(r#"{"HCaptcha_SiteKey":"abc","error":"invalid_grant"}"#).unwrap();
        assert!(matches!(parse_login_error(&captcha), Err(VaultError::Auth(m)) if m.contains("captcha")));

        let detail = parse_json(
            r#"{"error":"invalid_grant","error_description":"invalid_username_or_password","ErrorModel":{"Message":"Username or password is incorrect. Try again."}}"#,
        )
        .unwrap();
        match parse_login_error(&detail) {
            Err(VaultError::AuthDetail(m)) => {
                assert_eq!(m, "Username or password is incorrect. Try again.");
            }
            _ => panic!("expected AuthDetail"),
        }

        let two_fa_v2 = parse_json(
            r#"{"TwoFactorProviders2":{"1":{"Email":"a***@e.com"},"0":null},"error":"invalid_grant"}"#,
        )
        .unwrap();
        match parse_login_error(&two_fa_v2) {
            Ok(LoginOutcome::TwoFactorRequired { providers }) => assert_eq!(providers, vec![0, 1]),
            _ => panic!("expected TwoFactorRequired from TwoFactorProviders2"),
        }

        let val_err = parse_json(
            r#"{"object":"error","message":"The model state is invalid.","validationErrors":{"Device-Identifier":["A valid device identifier is required."]}}"#,
        )
        .unwrap();
        match parse_login_error(&val_err) {
            Err(VaultError::AuthDetail(m)) => {
                assert_eq!(m, "Device-Identifier: A valid device identifier is required.");
            }
            _ => panic!("expected validationErrors AuthDetail"),
        }

        let lower_msg = parse_json(
            r#"{"object":"error","message":"Cannot send two-factor email.","validationErrors":null}"#,
        )
        .unwrap();
        match parse_login_error(&lower_msg) {
            Err(VaultError::AuthDetail(m)) => {
                assert_eq!(m, "Cannot send two-factor email.");
            }
            _ => panic!("expected lowercase message AuthDetail"),
        }

        let err_only = parse_json(r#"{"error":"invalid_client"}"#).unwrap();
        match parse_login_error(&err_only) {
            Err(VaultError::AuthDetail(m)) => assert_eq!(m, "invalid_client"),
            _ => panic!("expected error code AuthDetail"),
        }
    }

    #[test]
    fn normalizes_email_and_strips_code_whitespace() {
        assert_eq!(normalize_email("  Alice.Test@Example.COM \t"), "alice.test@example.com");
        assert_eq!(strip_whitespace(" 123 456\t\r\n "), "123456");
    }

    #[test]
    fn parses_master_password_unlock_pascal_and_camel_case() {
        let pascal = parse_json(
            r#"{"UserDecryptionOptions":{"MasterPasswordUnlock":{"Salt":"user@example.com","Kdf":{"KdfType":1,"Iterations":6,"Memory":32,"Parallelism":4},"MasterKeyWrappedUserKey":"2.iv|ct|mac"}}}"#,
        )
        .unwrap();
        let (salt, kdf, key) = parse_master_password_unlock(&pascal);
        assert_eq!(salt.as_deref(), Some("user@example.com"));
        assert_eq!(
            kdf,
            Some(KdfConfig::Argon2id { iterations: 6, memory_mb: 32, parallelism: 4 })
        );
        assert_eq!(key.as_deref(), Some("2.iv|ct|mac"));

        let camel = parse_json(
            r#"{"userDecryptionOptions":{"masterPasswordUnlock":{"salt":"a@b.com","kdf":{"kdfType":0,"iterations":600000},"masterKeyWrappedUserKey":"2.a|b|c"}}}"#,
        )
        .unwrap();
        let (salt2, kdf2, key2) = parse_master_password_unlock(&camel);
        assert_eq!(salt2.as_deref(), Some("a@b.com"));
        assert_eq!(kdf2, Some(KdfConfig::Pbkdf2Sha256 { iterations: 600_000 }));
        assert_eq!(key2.as_deref(), Some("2.a|b|c"));
    }
}
