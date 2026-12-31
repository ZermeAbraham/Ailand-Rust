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

/// Decrypts all non-deleted ciphers from a Bitwarden `/api/sync` JSON payload.
pub fn decrypt_sync_ciphers(sync_json: &str, key: &SymmetricKey) -> Result<Vec<VaultItem>, VaultError> {
    let root = parse_json(sync_json).ok_or(VaultError::Protocol("Invalid sync JSON"))?;
    let ciphers = root
        .get("ciphers")
        .or_else(|| root.get("Ciphers"))
        .and_then(JsonValue::as_array)
        .ok_or(VaultError::Protocol("Sync JSON missing ciphers array"))?;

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
        let name = decrypt_opt(c.get("name").or_else(|| c.get("Name")), key)
            .expose()
            .to_string();
        let notes = decrypt_opt(c.get("notes").or_else(|| c.get("Notes")), key);

        let mut username = SecretString::empty();
        let mut password = SecretString::empty();
        let mut totp_seed = None;
        let mut uris = Vec::new();

        if let Some(login) = c.get("login").or_else(|| c.get("Login")) {
            username = decrypt_opt(login.get("username").or_else(|| login.get("Username")), key);
            password = decrypt_opt(login.get("password").or_else(|| login.get("Password")), key);
            let totp = decrypt_opt(login.get("totp").or_else(|| login.get("Totp")), key);
            if !totp.is_empty() {
                totp_seed = Some(totp);
            }
            if let Some(arr) = login
                .get("uris")
                .or_else(|| login.get("Uris"))
                .and_then(JsonValue::as_array)
            {
                for u in arr {
                    let dec_uri = decrypt_opt(u.get("uri").or_else(|| u.get("Uri")), key);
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
}
