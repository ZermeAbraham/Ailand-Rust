//! Vault item model, encrypted Bitwarden sync decoder, and draft serializer.
//! Secret fields are stored in `SecretString` and wiped on drop (no `Debug`/`Display`).

use ailand_core::json::{json_escape, parse_json, JsonValue};

use crate::cipher::{decrypt_string, encrypt_string};
use crate::secret::{SecretString, SymmetricKey};
use crate::VaultError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultItemKind {
    Login = 1,
    SecureNote = 2,
    Card = 3,
    Identity = 4,
}

impl VaultItemKind {
    pub fn from_i64(n: i64) -> Self {
        match n {
            1 => Self::Login,
            2 => Self::SecureNote,
            3 => Self::Card,
            4 => Self::Identity,
            _ => Self::SecureNote,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultUri {
    pub uri: String,
    /// Bitwarden URI match detection: 0=Domain, 1=Host, 2=StartsWith, 3=Exact, 4=Regex, 5=Never.
    pub match_mode: Option<u8>,
}

/// Decrypted vault entry held solely in RAM while unlocked. Intentionally NO `Debug`/`Display`.
pub struct VaultItem {
    pub id: String,
    pub folder_id: Option<String>,
    pub kind: VaultItemKind,
    pub name: String,
    pub favorite: bool,
    pub revision_date: String,
    pub username: SecretString,
    pub password: SecretString,
    pub totp_seed: Option<SecretString>,
    pub notes: SecretString,
    pub uris: Vec<VaultUri>,
}

impl VaultItem {
    pub fn display_domain(&self) -> Option<String> {
        self.uris
            .iter()
            .find_map(|u| crate::find::extract_host(&u.uri))
    }

    pub fn has_totp(&self) -> bool {
        self.totp_seed.as_ref().is_some_and(|s| !s.is_empty())
    }
}

/// Editable login draft used for creating or updating items. Intentionally NO `Debug`/`Display`.
pub struct VaultDraft {
    pub id: Option<String>,
    pub folder_id: Option<String>,
    pub name: String,
    pub uri: String,
    pub username: SecretString,
    pub password: SecretString,
    pub totp_seed: Option<SecretString>,
    pub notes: SecretString,
    pub favorite: bool,
}

fn decrypt_opt(v: Option<&JsonValue>, key: &SymmetricKey) -> SecretString {
    let Some(s) = v.and_then(JsonValue::as_str) else {
        return SecretString::empty();
    };
    if s.is_empty() {
        return SecretString::empty();
    }
    decrypt_string(s, key).unwrap_or_else(|_| SecretString::empty())
}

/// Profile metadata extracted from a Bitwarden `/api/sync` payload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncProfileInfo {
    pub email: Option<String>,
    pub protected_key: Option<String>,
    pub kdf_salt: Option<String>,
    pub kdf: Option<crate::cipher::KdfConfig>,
}

/// Scans top-level JSON keys without allocating and returns the exact raw value slice
/// matching `key_lower` or `key_pascal`.
fn extract_top_level_json_field_slice<'a>(
    json: &'a str,
    key_lower: &str,
    key_pascal: &str,
) -> Option<&'a str> {
    let mut found: Option<&'a str> = None;
    let _ = crate::lock::scan_top_level_object_fields(json, |k, v| {
        if k == key_lower || k == key_pascal {
            found = Some(v);
            false
        } else {
            true
        }
    });
    found
}

/// Extracts profile email, protected user key, and `userDecryptionOptions.masterPasswordUnlock`
/// fields from a Bitwarden `/api/sync` JSON payload.
pub fn extract_sync_profile_info(sync_json: &str) -> SyncProfileInfo {
    let profile_opt = extract_top_level_json_field_slice(sync_json, "profile", "Profile")
        .and_then(parse_json);
    let owned_root;
    let profile = match profile_opt.as_ref() {
        Some(p) => p,
        None => {
            let Some(root) = parse_json(sync_json) else {
                return SyncProfileInfo::default();
            };
            owned_root = root;
            let Some(p) = owned_root.get("profile").or_else(|| owned_root.get("Profile")) else {
                return SyncProfileInfo::default();
            };
            p
        }
    };
    let email = profile
        .get("email")
        .or_else(|| profile.get("Email"))
        .and_then(JsonValue::as_str)
        .map(String::from);
    let (mpu_salt, mpu_kdf, mpu_key) = crate::bitwarden::parse_master_password_unlock(profile);
    let protected_key = profile
        .get("key")
        .or_else(|| profile.get("Key"))
        .and_then(JsonValue::as_str)
        .map(String::from)
        .or(mpu_key);
    SyncProfileInfo {
        email,
        protected_key,
        kdf_salt: mpu_salt,
        kdf: mpu_kdf,
    }
}

/// Decrypts all non-deleted ciphers from a Bitwarden `/api/sync` JSON payload.
pub fn decrypt_sync_ciphers(sync_json: &str, key: &SymmetricKey) -> Result<Vec<VaultItem>, VaultError> {
    let ciphers_parsed = extract_top_level_json_field_slice(sync_json, "ciphers", "Ciphers")
        .and_then(parse_json);
    let fallback_root;
    let ciphers = match ciphers_parsed.as_ref().and_then(JsonValue::as_array) {
        Some(arr) => arr,
        None => {
            fallback_root = parse_json(sync_json).ok_or(VaultError::Protocol("Invalid sync JSON"))?;
            fallback_root
                .get("ciphers")
                .or_else(|| fallback_root.get("Ciphers"))
                .and_then(JsonValue::as_array)
                .ok_or(VaultError::Protocol("Sync JSON missing ciphers array"))?
        }
    };

    let mut out = Vec::with_capacity(ciphers.len());
    for c in ciphers {
        // Skip soft-deleted items in trash.
        let deleted = c.get("deletedDate").or_else(|| c.get("DeletedDate"));
        if deleted.is_some_and(|d| !matches!(d, JsonValue::Null)) {
            continue;
        }
        let id = c
            .get("id")
            .or_else(|| c.get("Id"))
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            continue;
        }
        let folder_id = c
            .get("folderId")
            .or_else(|| c.get("FolderId"))
            .and_then(JsonValue::as_str)
            .map(String::from);
        let kind = VaultItemKind::from_i64(
            c.get("type")
                .or_else(|| c.get("Type"))
                .and_then(JsonValue::as_i64)
                .unwrap_or(2),
        );
        let favorite = c
            .get("favorite")
            .or_else(|| c.get("Favorite"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let revision_date = c
            .get("revisionDate")
            .or_else(|| c.get("RevisionDate"))
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let per_item_key = c
            .get("key")
            .or_else(|| c.get("Key"))
            .and_then(JsonValue::as_str)
            .filter(|s| !s.is_empty())
            .and_then(|s| crate::cipher::decrypt_protected_symmetric_key(s, key).ok());
        let item_key = per_item_key.as_ref().unwrap_or(key);

        let v2_blob = c
            .get("data")
            .or_else(|| c.get("Data"))
            .and_then(JsonValue::as_str)
            .filter(|s| s.contains("format_version"))
            .and_then(|s| crate::cose::unseal_cipher_blob_v1(s, item_key).ok());

        let (name, notes, username, password, totp_seed, uris) = if let Some(blob) = v2_blob {
            (
                blob.name,
                blob.notes,
                blob.username,
                blob.password,
                blob.totp_seed,
                blob.uris,
            )
        } else {
            let name = decrypt_opt(c.get("name").or_else(|| c.get("Name")), item_key)
                .expose()
                .to_string();
            let notes = decrypt_opt(c.get("notes").or_else(|| c.get("Notes")), item_key);

            let mut username = SecretString::empty();
            let mut password = SecretString::empty();
            let mut totp_seed = None;
            let mut uris = Vec::new();

            if let Some(login) = c.get("login").or_else(|| c.get("Login")) {
                username =
                    decrypt_opt(login.get("username").or_else(|| login.get("Username")), item_key);
                password =
                    decrypt_opt(login.get("password").or_else(|| login.get("Password")), item_key);
                let totp = decrypt_opt(login.get("totp").or_else(|| login.get("Totp")), item_key);
                if !totp.is_empty() {
                    totp_seed = Some(totp);
                }
                if let Some(arr) = login
                    .get("uris")
                    .or_else(|| login.get("Uris"))
                    .and_then(JsonValue::as_array)
                {
                    for u in arr {
                        let dec_uri = decrypt_opt(u.get("uri").or_else(|| u.get("Uri")), item_key);
                        let uri_str = dec_uri.expose().trim().to_string();
                        if !uri_str.is_empty() {
                            let match_mode = u
                                .get("match")
                                .or_else(|| u.get("Match"))
                                .and_then(JsonValue::as_i64)
                                .and_then(|n| u8::try_from(n).ok());
                            uris.push(VaultUri { uri: uri_str, match_mode });
                        }
                    }
                }
            }
            (name, notes, username, password, totp_seed, uris)
        };

        out.push(VaultItem {
            id,
            folder_id,
            kind,
            name,
            favorite,
            revision_date,
            username,
            password,
            totp_seed,
            notes,
            uris,
        });
    }
    Ok(out)
}

/// Encrypts a login draft into a Bitwarden `CipherRequestModel` JSON body.
pub fn encrypt_draft_to_cipher_json(
    draft: &VaultDraft,
    key: &SymmetricKey,
) -> Result<SecretString, VaultError> {
    let enc_name = encrypt_string(draft.name.trim(), key)?;
    let enc_user = if draft.username.is_empty() {
        String::from("null")
    } else {
        format!("\"{}\"", json_escape(&encrypt_string(draft.username.expose(), key)?))
    };
    let enc_pass = if draft.password.is_empty() {
        String::from("null")
    } else {
        format!("\"{}\"", json_escape(&encrypt_string(draft.password.expose(), key)?))
    };
    let enc_totp = match draft.totp_seed.as_ref().filter(|s| !s.is_empty()) {
        Some(seed) => format!("\"{}\"", json_escape(&encrypt_string(seed.expose(), key)?)),
        None => String::from("null"),
    };
    let enc_notes = if draft.notes.is_empty() {
        String::from("null")
    } else {
        format!("\"{}\"", json_escape(&encrypt_string(draft.notes.expose(), key)?))
    };
    let uris_json = if draft.uri.trim().is_empty() {
        String::from("[]")
    } else {
        let eu = encrypt_string(draft.uri.trim(), key)?;
        format!(r#"[{{"uri":"{}","match":null}}]"#, json_escape(&eu))
    };
    let folder_json = match &draft.folder_id {
        Some(fid) if !fid.is_empty() => format!("\"{}\"", json_escape(fid)),
        _ => String::from("null"),
    };
    let body = format!(
        r#"{{"type":1,"organizationId":null,"folderId":{folder_json},"name":"{}","notes":{enc_notes},"favorite":{},"login":{{"username":{enc_user},"password":{enc_pass},"totp":{enc_totp},"uris":{uris_json}}},"fields":[],"passwordHistory":[],"reprompt":0}}"#,
        json_escape(&enc_name),
        draft.favorite,
    );
    Ok(SecretString::new(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cipher::stretch_master_key;
    use crate::secret::SecretKey32;

    #[test]
    fn draft_encrypt_and_sync_decrypt_round_trip() {
        let mk = SecretKey32::new([0x33u8; 32]);
        let key = stretch_master_key(&mk).unwrap();
        let draft = VaultDraft {
            id: None,
            folder_id: None,
            name: "GitHub".into(),
            uri: "https://github.com/login".into(),
            username: SecretString::from_str_copy("alice@example.com"),
            password: SecretString::from_str_copy("super-secret-pw!"),
            totp_seed: Some(SecretString::from_str_copy("JBSWY3DPEHPK3PXP")),
            notes: SecretString::from_str_copy("personal"),
            favorite: true,
        };
        let req_json = encrypt_draft_to_cipher_json(&draft, &key).unwrap();
        // Verify plaintext secrets never appear in serialized request JSON.
        assert!(!req_json.expose().contains("super-secret-pw!"));
        assert!(!req_json.expose().contains("alice@example.com"));
        assert!(!req_json.expose().contains("JBSWY3DPEHPK3PXP"));

        // Wrap it as a sync payload and verify decryption.
        let mut inner = req_json.expose().to_string();
        inner.insert_str(1, r#""id":"cipher-1","deletedDate":null,"revisionDate":"2026-01-01T00:00:00Z","#);
        let sync = format!(r#"{{"ciphers":[{inner}]}}"#);
        let items = decrypt_sync_ciphers(&sync, &key).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "cipher-1");
        assert_eq!(items[0].name, "GitHub");
        assert_eq!(items[0].username.expose(), "alice@example.com");
        assert_eq!(items[0].password.expose(), "super-secret-pw!");
        assert_eq!(items[0].totp_seed.as_ref().unwrap().expose(), "JBSWY3DPEHPK3PXP");
        assert!(items[0].favorite);
        assert_eq!(items[0].display_domain().as_deref(), Some("github.com"));
    }

    #[test]
    fn decrypt_sync_ciphers_handles_v2_sealed_cipher_blob() {
        const WK_B64: &str =
            "ytx2yTeNHMbFXIV0Et+PdH12TP6Od/SSJPryvQPqh3xacJI6Z1f3fyRjvNa5mhq/jncIN6KRkv+2j3EaS2D9cA==";
        const SEALED_JSON: &str = r#"{"format_version":1,"wrapped_cek":"2.lWM2PaWJINJGmKz4FMN8ew==|bZ5qtkbxjniS1098TVzm63IKQOUgffznGkPP9LqvT5i7Y9wLjlhpxAB2h3icZvgGGtlMBWv5I21GnlcNjG830EBFyC+VaaeJtJoslu0+zpo=|jy4zv45oVDgbBV9N+E38I1KKHgMbZ+agJvGgHH+82Ls=","envelope":"g1hHpQEDA3gjYXBwbGljYXRpb24veC5iaXR3YXJkZW4uY2Jvci1wYWRkZWQEUOsIztihvsPzeLfnHjp76pY6AAE4gQI6AAE4gAGhBUzhTmCubZnEmR36ZJtYcUPFbv7gfSbFKNpQVoO/LB0Rc+xusns6bnK5oX972HnKQ6JRX4lYGrHoXxQFU15WJFqEVFR9QJf3wb3UjdVQ9d0aIGZuPr3H+TGr8rNk0UrEDcPsPrLEoEMkPgXqCwpd9aevAJM/6UqnzsqEK4NSBBTT"}"#;

        let wk_bytes = ailand_core::base64::decode(WK_B64).unwrap();
        let user_key = SymmetricKey::xaes_256_gcm([0x42u8; 32], [0x13u8; 16]);
        let cose_wk = crate::cose::encrypt_cose_encrypt0_utf8(
            "",
            &user_key,
        );
        assert!(cose_wk.is_ok());

        // Encrypt the raw 64-byte cipher key as a type-7 COSE payload under the user's XAES-256-GCM key.
        let sym_wk = SymmetricKey::from_64(&wk_bytes).unwrap();
        let data_escaped = json_escape(SEALED_JSON);
        let sync_direct = format!(
            r#"{{"ciphers":[{{"id":"v2-1","type":2,"favorite":false,"deletedDate":null,"revisionDate":"2026-01-01T00:00:00Z","data":"{data_escaped}"}}]}}"#
        );
        let items = decrypt_sync_ciphers(&sync_direct, &sym_wk).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "Test Cipher");
        assert_eq!(items[0].notes.expose(), "Some notes");
    }

    #[test]
    fn sync_slice_extractors_ignore_large_sibling_sections() {
        let mk = SecretKey32::new([0x55u8; 32]);
        let key = stretch_master_key(&mk).unwrap();
        let draft = VaultDraft {
            id: None,
            folder_id: None,
            name: "Example".into(),
            uri: "https://example.com".into(),
            username: SecretString::from_str_copy("bob"),
            password: SecretString::from_str_copy("pw"),
            totp_seed: None,
            notes: SecretString::empty(),
            favorite: false,
        };
        let mut inner = encrypt_draft_to_cipher_json(&draft, &key).unwrap().expose().to_string();
        inner.insert_str(1, r#""id":"c-42","deletedDate":null,"revisionDate":"2026-01-01T00:00:00Z","#);
        let noise = format!(r#"{{"decoy":"{}","ciphers":[]}}"#, "z".repeat(4096));
        let sync = format!(
            r#"{{"folders":[{noise}],"profile":{{"email":"bob@example.com","key":"2.k|c|m"}},"ciphers":[{inner}],"domains":{noise},"sends":[{noise}]}}"#
        );
        let prof = extract_sync_profile_info(&sync);
        assert_eq!(prof.email.as_deref(), Some("bob@example.com"));
        assert_eq!(prof.protected_key.as_deref(), Some("2.k|c|m"));
        let items = decrypt_sync_ciphers(&sync, &key).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "c-42");
        assert_eq!(items[0].name, "Example");
    }
}
