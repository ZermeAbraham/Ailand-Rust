//! Safe zero-dependency ZIP extraction using Windows `tar.exe` with Zip-Slip protection.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const MAX_UNZIP_ENTRIES: usize = 5_000;
pub const MAX_UNZIP_TOTAL_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB

const RESERVED_WIN_NAMES: &[&str] = &[
    "con", "prn", "aux", "nul",
    "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9",
    "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Rejects Zip-Slip paths (`..`, leading `/` or `\`, drive/ADS `:`, reserved Windows names, NUL).
pub fn is_safe_archive_entry(entry: &str) -> bool {
    let trimmed = entry.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.contains(':') {
        return false;
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return false;
    }
    for part in trimmed.split(['/', '\\']) {
        if part == ".." {
            return false;
        }
        let stem = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end_matches(' ')
            .to_ascii_lowercase();
        if !stem.is_empty() && RESERVED_WIN_NAMES.contains(&stem.as_str()) {
            return false;
        }
    }
    true
}

/// Lists archive entries and ensures count ≤ `MAX_UNZIP_ENTRIES` and all paths are safe.
pub fn validate_zip_listing(listing: &str) -> Result<usize, String> {
    let mut count = 0usize;
    for line in listing.lines() {
        let entry = line.trim_end_matches('\r');
        if entry.is_empty() {
            continue;
        }
        count += 1;
        if count > MAX_UNZIP_ENTRIES {
            return Err(format!("El ZIP excede el límite de {MAX_UNZIP_ENTRIES} archivos"));
        }
        if !is_safe_archive_entry(entry) {
            return Err(format!("Ruta insegura detectada en ZIP: {entry}"));
        }
    }
    if count == 0 {
        return Err(String::from("El archivo ZIP está vacío"));
    }
    Ok(count)
}

fn find_unique_extract_dir(zip_path: &Path) -> PathBuf {
    let parent = zip_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = zip_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("extracted");
    let first = parent.join(stem);
    if !first.exists() {
        return first;
    }
    for i in 2..=99 {
        let candidate = parent.join(format!("{stem} ({i})"));
        if !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{stem}_ailand"))
}

/// Safely extracts a `.zip` archive into a sibling directory (or `dest_dir` if provided).
/// Returns `(extracted_dir, entry_count)`.
pub fn extract_zip_safely(
    zip_path: &Path,
    dest_dir: Option<&Path>,
) -> Result<(PathBuf, usize), String> {
    let mut noop = |_pct: u8| {};
    extract_zip_safely_with_progress(zip_path, dest_dir, &mut noop)
}

/// Same as `extract_zip_safely`, emitting real `0..=100` progress by counting `tar.exe -xvf` entries.
pub fn extract_zip_safely_with_progress(
    zip_path: &Path,
    dest_dir: Option<&Path>,
    on_progress: &mut dyn FnMut(u8),
) -> Result<(PathBuf, usize), String> {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    if !zip_path.is_file() {
        return Err(String::from("Archivo ZIP no encontrado"));
    }
    let meta = std::fs::metadata(zip_path)
        .map_err(|e| format!("No se pudo leer tamaño del ZIP: {e}"))?;
    if meta.len() > MAX_UNZIP_TOTAL_BYTES {
        return Err(format!(
            "El archivo ZIP excede el límite de {} MB",
            MAX_UNZIP_TOTAL_BYTES / (1024 * 1024)
        ));
    }
    // Inspect Central Directory directly in Rust first (checks uncompressed size, symlinks, paths).
    let count = crate::zip_inspect::inspect_zip_central_directory(zip_path)?;
    let tar_exe = crate::zip_inspect::system32_tar_path();

    let target = match dest_dir {
        Some(d) => d.to_path_buf(),
        None => find_unique_extract_dir(zip_path),
    };
    std::fs::create_dir_all(&target)
        .map_err(|e| format!("No se pudo crear carpeta destino: {e}"))?;

    on_progress(0);
    let mut child = Command::new(tar_exe)
        .arg("-xvf")
        .arg(zip_path)
        .arg("-C")
        .arg(&target)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Error extrayendo ZIP: {e}"))?;

    let mut done = 0usize;
    let mut last_pct = 0u8;
    let denom = count.max(1);
    if let Some(stderr) = child.stderr.take() {
        let reader = BufReader::new(stderr);
        for line in reader.lines().map_while(Result::ok) {
            if !line.trim().is_empty() {
                done = done.saturating_add(1);
                let pct = ((done.saturating_mul(100)) / denom).min(99) as u8;
                if pct != last_pct {
                    last_pct = pct;
                    on_progress(pct);
                }
            }
        }
    }

    let status = child
        .wait()
        .map_err(|e| format!("Error esperando tar.exe: {e}"))?;
    if !status.success() {
        return Err(String::from("tar.exe devolvió error al extraer"));
    }
    on_progress(100);
    Ok((target, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_zip_slip_and_absolute_paths() {
        assert!(is_safe_archive_entry("docs/readme.txt"));
        assert!(is_safe_archive_entry("folder/sub/file..name.txt"));
        assert!(!is_safe_archive_entry("../evil.exe"));
        assert!(!is_safe_archive_entry("a/../../evil.exe"));
        assert!(!is_safe_archive_entry("a\\..\\evil.exe"));
        assert!(!is_safe_archive_entry("/etc/passwd"));
        assert!(!is_safe_archive_entry("\\Windows\\System32\\x.dll"));
        assert!(!is_safe_archive_entry("C:\\Windows\\x.dll"));
        assert!(!is_safe_archive_entry("c:relative.txt"));
        assert!(!is_safe_archive_entry("notes.txt:Zone.Identifier"));
        assert!(!is_safe_archive_entry("CON.txt"));
        assert!(!is_safe_archive_entry("sub/nul"));
        assert!(!is_safe_archive_entry("dir/LPT1.log"));
        assert!(!is_safe_archive_entry("ok\0bad"));
    }

    #[test]
    fn enforces_max_entry_limit() {
        let mut big = String::new();
        for i in 0..=MAX_UNZIP_ENTRIES {
            big.push_str(&format!("file_{i}.txt\n"));
        }
        assert!(validate_zip_listing(&big).is_err());
        assert_eq!(validate_zip_listing("a.txt\nb/c.txt\n").unwrap(), 2);
        assert!(validate_zip_listing("").is_err());
    }

    #[test]
    fn zip_limits_are_1gb_and_5000_entries_with_round_trip() {
        assert_eq!(MAX_UNZIP_ENTRIES, 5_000);
        assert_eq!(MAX_UNZIP_TOTAL_BYTES, 1024 * 1024 * 1024);
        assert_eq!(crate::zip_writer::MAX_ZIP_FILES, 5_000);
        assert_eq!(crate::zip_writer::MAX_ZIP_TOTAL_BYTES, 1024 * 1024 * 1024);

        let root = std::env::temp_dir().join(format!("ailand_zip_rt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let src_dir = root.join("src");
        let nested = src_dir.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let f1 = src_dir.join("hello.txt");
        let f2 = nested.join("stream.bin");
        let payload: Vec<u8> = (0..(300 * 1024)).map(|i| (i % 251) as u8).collect();
        std::fs::write(&f1, b"ailand zip roundtrip").unwrap();
        std::fs::write(&f2, &payload).unwrap();

        let out_zip = root.join("archive.zip");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let count = crate::zip_writer::compress_paths_to_zip(std::slice::from_ref(&src_dir), &out_zip, &cancel)
            .expect("compress_paths_to_zip");
        assert_eq!(count, 2);

        let ext_dir = root.join("out");
        let (dir, n) = extract_zip_safely(&out_zip, Some(&ext_dir)).expect("extract_zip_safely");
        assert!(n >= 2);
        assert_eq!(std::fs::read(dir.join("src").join("hello.txt")).unwrap(), b"ailand zip roundtrip");
        assert_eq!(std::fs::read(dir.join("src").join("nested").join("stream.bin")).unwrap(), payload);
        let _ = std::fs::remove_dir_all(&root);
    }
}
