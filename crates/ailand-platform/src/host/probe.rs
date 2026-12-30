//! Safe read-only live probe for Gemini SSE (`winhttp.dll`) and IMAP TLS (`SchannelStream`).
//! Never prints, logs, or returns API keys, passwords, emails, or OTP codes.

pub(super) fn run_services_probe() -> String {
    let mut lines = Vec::with_capacity(2);
    let Some(db) = ailand_storage::Storage::open_default() else {
        return String::from("GEMINI_PROBE | ok=false | detail=No db\nIMAP_PROBE | ok=false | detail=No db");
    };

    match db.get_secret("gemini_api_key") {
        Some(key) if !key.trim().is_empty() => match ailand_productivity::probe_gemini_once(&key) {
            Ok(detail) => lines.push(format!("GEMINI_PROBE | ok=true | detail={detail}")),
            Err(err) => lines.push(format!("GEMINI_PROBE | ok=false | detail={err}")),
        },
        _ => lines.push("GEMINI_PROBE | ok=false | detail=Sin API Key en DPAPI".into()),
    }

    let settings = db
        .get_setting("app_settings")
        .and_then(|raw| ailand_core::AppSettings::from_json(&raw))
        .unwrap_or_default();
    let pw = db.get_secret("otp_imap_password").unwrap_or_default();
    if settings.imap_email.trim().is_empty() || pw.is_empty() {
        lines.push("IMAP_PROBE | ok=false | detail=Sin credenciales IMAP".into());
    } else {
        let cfg = ailand_productivity::ImapConfig {
            provider: settings.imap_provider,
            host: settings.imap_host,
            port: settings.imap_port,
            email: settings.imap_email,
            password: pw,
            initial_uidvalidity: None,
            initial_last_uid: None,
        };
        match ailand_productivity::probe_imap_diagnostics(&cfg) {
            Ok(detail) => lines.push(format!("IMAP_PROBE | ok=true | detail={detail}")),
            Err(err) => lines.push(format!("IMAP_PROBE | ok=false | detail={err}")),
        }
    }
    lines.join("\n")
}
