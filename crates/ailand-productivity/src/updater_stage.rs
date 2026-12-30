//! Base64-safe PowerShell self-replace staging for verified `.exe` updates.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ailand_core::{base64, sha256_hex};

fn ps_b64_utf8_expr(path: &Path) -> String {
    let b64 = base64::encode(path.to_string_lossy().as_bytes());
    format!("[System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{b64}'))")
}

fn update_script_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let dir = PathBuf::from(local).join("AilandNative").join("update");
        if fs::create_dir_all(&dir).is_ok() {
            return dir;
        }
    }
    std::env::temp_dir()
}

/// Generates a uniquely-named updater script using Base64-decoded UTF-8 paths (immune to
/// ASCII and Unicode smart-quote injection), re-verifies SHA-256 before swapping, retries
/// `Move-Item`, and cleans up `.exe.bak` on success.
pub fn stage_self_replace_update(downloaded_exe: &Path) -> Result<PathBuf, String> {
    let ext = downloaded_exe
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if !ext.eq_ignore_ascii_case("exe") {
        return Err("Solo se permite auto-reemplazo directo desde un binario .exe verificado".into());
    }
    let exe_bytes = fs::read(downloaded_exe).map_err(|e| e.to_string())?;
    let expected_sha = sha256_hex(&exe_bytes);
    drop(exe_bytes);

    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = update_script_dir();
    let script_path = dir.join(format!("ailand_apply_{pid}_{nanos}.ps1"));

    let cur_expr = ps_b64_utf8_expr(&current_exe);
    let bak_expr = ps_b64_utf8_expr(&current_exe.with_extension("exe.bak"));
    let new_expr = ps_b64_utf8_expr(downloaded_exe);
    let script = format!(
        "$ErrorActionPreference = 'Stop'\r\n\
         try {{ Wait-Process -Id {pid} -Timeout 30 -ErrorAction SilentlyContinue }} catch {{}}\r\n\
         $cur = {cur_expr}\r\n\
         $bak = {bak_expr}\r\n\
         $new = {new_expr}\r\n\
         $actual = (Get-FileHash -LiteralPath $new -Algorithm SHA256).Hash.ToLowerInvariant()\r\n\
         if ($actual -ne '{expected_sha}') {{ Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue; exit 2 }}\r\n\
         Copy-Item -LiteralPath $cur -Destination $bak -Force\r\n\
         try {{\r\n\
           $moved = $false\r\n\
           for ($i = 0; $i -lt 5; $i++) {{\r\n\
             try {{ Move-Item -LiteralPath $new -Destination $cur -Force; $moved = $true; break }} catch {{ Start-Sleep -Milliseconds 300 }}\r\n\
           }}\r\n\
           if (-not $moved) {{ throw 'No se pudo reemplazar el ejecutable' }}\r\n\
           Start-Process -FilePath $cur\r\n\
           Remove-Item -LiteralPath $bak -Force -ErrorAction SilentlyContinue\r\n\
         }} catch {{\r\n\
           if (Test-Path -LiteralPath $bak) {{ Copy-Item -LiteralPath $bak -Destination $cur -Force }}\r\n\
           Start-Process -FilePath $cur\r\n\
         }} finally {{\r\n\
           Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue\r\n\
         }}\r\n"
    );
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&script_path)
        .map_err(|e| e.to_string())?;
    f.write_all(script.as_bytes()).map_err(|e| e.to_string())?;
    Ok(script_path)
}
