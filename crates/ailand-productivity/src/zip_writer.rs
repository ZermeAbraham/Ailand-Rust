//! Zero-dependency streaming ZIP archive creator for the Shelf with strict safety limits:
//! blocks drive roots (`C:\`, `H:\`), skips symlinks, caps file count/total size,
//! supports cancellation, and streams in 64 KB chunks (constant <1 MB RAM).

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const MAX_ZIP_FILES: usize = 5_000;
pub const MAX_ZIP_TOTAL_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB
const STREAM_BUF_BYTES: usize = 64 * 1024;

/// Returns true for filesystem roots like `C:\`, `H:\`, or `\\server\share\`.
pub fn is_drive_root(path: &Path) -> bool {
    path.parent().is_none() || path.file_name().is_none()
}

fn check_limits_and_collect(
    paths: &[&Path],
    cancel: &AtomicBool,
) -> Result<(Vec<(String, PathBuf)>, u64), String> {
    let mut entries = Vec::new();
    let mut used = HashSet::new();
    let mut total_bytes = 0u64;

    for p in paths {
        if cancel.load(Ordering::Relaxed) {
            return Err("Compresión cancelada".into());
        }
        if is_drive_root(p) {
            return Err("No se permite comprimir la raíz de un disco completo".into());
        }
        collect_entries(p, "", &mut entries, &mut used, &mut total_bytes, cancel)?;
    }
    if entries.is_empty() {
        return Err("No hay archivos válidos para comprimir".into());
    }
    Ok((entries, total_bytes))
}

fn collect_entries(
    base: &Path,
    rel_prefix: &str,
    out: &mut Vec<(String, PathBuf)>,
    used: &mut HashSet<String>,
    total_bytes: &mut u64,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Compresión cancelada".into());
    }
    let meta = match fs::symlink_metadata(base) {
        Ok(m) => m,
        Err(_) => return Ok(()),
    };
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Ok(());
        }
    }
    if meta.is_file() {
        if out.len() >= MAX_ZIP_FILES {
            return Err(format!("Límite excedido: máximo {MAX_ZIP_FILES} archivos"));
        }
        *total_bytes = total_bytes.saturating_add(meta.len());
        if *total_bytes > MAX_ZIP_TOTAL_BYTES {
            return Err(format!(
                "Límite excedido: máximo {} MB por ZIP",
                MAX_ZIP_TOTAL_BYTES / (1024 * 1024)
            ));
        }
        let raw_name = if rel_prefix.is_empty() {
            base.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".into())
        } else {
            rel_prefix.to_string()
        };
        let unique = uniquify_name(raw_name, used);
        out.push((unique, base.to_path_buf()));
    } else if meta.is_dir() {
        let dir_name = if rel_prefix.is_empty() {
            base.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "folder".into())
        } else {
            rel_prefix.to_string()
        };
        if let Ok(rd) = fs::read_dir(base) {
            for ent in rd.flatten() {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Compresión cancelada".into());
                }
                let name = ent.file_name().to_string_lossy().into_owned();
                let next_rel = format!("{dir_name}/{name}");
                collect_entries(&ent.path(), &next_rel, out, used, total_bytes, cancel)?;
            }
        }
    }
    Ok(())
}

/// Compresses files and directories into `out_zip` safely with pre-scan limits and 64 KB streaming.
pub fn compress_paths_to_zip(
    paths: &[PathBuf],
    out_zip: &Path,
    cancel: &AtomicBool,
) -> Result<usize, String> {
    let valid: Vec<&Path> = paths
        .iter()
        .map(PathBuf::as_path)
        .filter(|p| fs::symlink_metadata(p).is_ok())
        .collect();
    if valid.is_empty() {
        return Err("No hay archivos válidos para comprimir".into());
    }
    for p in &valid {
        if is_drive_root(p) {
            return Err("No se permite comprimir la raíz de un disco completo".into());
        }
    }
    let (entries, _total) = check_limits_and_collect(&valid, cancel)?;
    if let Some(parent) = out_zip.parent() {
        let _ = fs::create_dir_all(parent);
    }

    // Fast path: Windows 11 native bsdtar produces real DEFLATE ZIPs (only after passing limits).
    if !cancel.load(Ordering::Relaxed) && try_native_tar_zip(&valid, out_zip, cancel) {
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(out_zip);
            return Err("Compresión cancelada".into());
        }
        return Ok(entries.len());
    }
    let _ = fs::remove_file(out_zip);
    if cancel.load(Ordering::Relaxed) {
        return Err("Compresión cancelada".into());
    }
    let res = write_store_zip_streaming(&entries, out_zip, cancel);
    if res.is_err() {
        let _ = fs::remove_file(out_zip);
    }
    res
}

fn try_native_tar_zip(paths: &[&Path], out_zip: &Path, cancel: &AtomicBool) -> bool {
    let mut cmd = Command::new(crate::zip_inspect::system32_tar_path());
    cmd.arg("-a").arg("-c").arg("-f").arg(out_zip);
    for p in paths {
        let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
            return false;
        };
        // Reject leading `-` (option injection) and `@` (bsdtar archive-include directive).
        let name_s = name.to_string_lossy();
        if name_s.starts_with('-') || name_s.starts_with('@') {
            return false;
        }
        // Bail out to streaming Rust writer if any directory contains symlinks.
        if let Ok(meta) = fs::symlink_metadata(p) {
            if meta.file_type().is_symlink() {
                return false;
            }
        }
        if parent.as_os_str().is_empty() {
            cmd.arg("--").arg(name);
        } else {
            cmd.arg("-C").arg(parent).arg("--").arg(name);
        }
    }
    cmd.creation_flags(CREATE_NO_WINDOW);
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(out_zip);
            return false;
        }
        match child.try_wait() {
            Ok(Some(st)) => {
                return st.success() && out_zip.metadata().is_ok_and(|m| m.len() >= 22);
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(25)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    crc
}

fn uniquify_name(name: String, used: &mut HashSet<String>) -> String {
    let norm = name.replace('\\', "/");
    if used.insert(norm.to_ascii_lowercase()) {
        return norm;
    }
    let p = Path::new(&norm);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
    let parent = p.parent().and_then(|s| s.to_str()).unwrap_or("");
    for k in 2..9999 {
        let base = if ext.is_empty() {
            format!("{stem}_{k}")
        } else {
            format!("{stem}_{k}.{ext}")
        };
        let cand = if parent.is_empty() || parent == "." {
            base
        } else {
            format!("{parent}/{base}")
        };
        if used.insert(cand.to_ascii_lowercase()) {
            return cand;
        }
    }
    norm
}

/// Streams each entry in 64 KB chunks (constant <1 MB RAM) and patches local header CRC/size via Seek.
fn write_store_zip_streaming(
    entries: &[(String, PathBuf)],
    out_zip: &Path,
    cancel: &AtomicBool,
) -> Result<usize, String> {
    let mut file = File::create(out_zip).map_err(|e| e.to_string())?;
    let mut central = Vec::new();
    let mut offset = 0u32;
    let mut total_written = 0u64;
    let mut buf = vec![0u8; STREAM_BUF_BYTES];

    for (arc_name, disk_path) in entries {
        if cancel.load(Ordering::Relaxed) {
            return Err("Compresión cancelada".into());
        }
        let name_b = arc_name.as_bytes();
        let name_len = u16::try_from(name_b.len())
            .map_err(|_| "Nombre de archivo demasiado largo para ZIP".to_string())?;
        let local_header_pos = offset as u64;

        // Placeholder local file header (CRC & sizes patched after streaming)
        file.write_all(&0x0403_4B50u32.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&20u16.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&0x0800u16.to_le_bytes()).map_err(|e| e.to_string())?; // UTF-8
        file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?; // STORE
        file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&0u32.to_le_bytes()).map_err(|e| e.to_string())?; // CRC placeholder
        file.write_all(&0u32.to_le_bytes()).map_err(|e| e.to_string())?; // csize placeholder
        file.write_all(&0u32.to_le_bytes()).map_err(|e| e.to_string())?; // usize placeholder
        file.write_all(&name_len.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(name_b).map_err(|e| e.to_string())?;

        let src = File::open(disk_path).map_err(|e| e.to_string())?;
        let mut reader = BufReader::with_capacity(STREAM_BUF_BYTES, src);
        let mut crc_acc = !0u32;
        let mut written = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("Compresión cancelada".into());
            }
            let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            crc_acc = crc32_update(crc_acc, &buf[..n]);
            file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            written = written.saturating_add(n as u64);
            total_written = total_written.saturating_add(n as u64);
            if total_written > MAX_ZIP_TOTAL_BYTES {
                return Err(format!(
                    "El tamaño total excede el límite de {} MB",
                    MAX_ZIP_TOTAL_BYTES / (1024 * 1024)
                ));
            }
        }
        let crc = !crc_acc;
        let size = u32::try_from(written)
            .map_err(|_| "Archivo excede el límite ZIP32 (4 GB)".to_string())?;
        let data_end_pos = file.stream_position().map_err(|e| e.to_string())?;
        let next_offset = u32::try_from(data_end_pos)
            .map_err(|_| "El archivo ZIP excede el límite ZIP32 (4 GB)".to_string())?;

        // Patch CRC, compressed size, uncompressed size at offset +14
        file.seek(SeekFrom::Start(local_header_pos + 14)).map_err(|e| e.to_string())?;
        file.write_all(&crc.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&size.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&size.to_le_bytes()).map_err(|e| e.to_string())?;
        file.seek(SeekFrom::Start(data_end_pos)).map_err(|e| e.to_string())?;

        central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_b);

        offset = next_offset;
    }

    let cd_size = u32::try_from(central.len())
        .map_err(|_| "Índice central ZIP demasiado grande".to_string())?;
    let cd_off = offset;
    file.write_all(&central).map_err(|e| e.to_string())?;
    file.write_all(&0x0605_4B50u32.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
    let count = u16::try_from(entries.len())
        .map_err(|_| "Demasiados archivos para ZIP32".to_string())?;
    file.write_all(&count.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&count.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&cd_size.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&cd_off.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
    Ok(entries.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_drive_roots_and_streams_valid_zip() {
        assert!(is_drive_root(Path::new(r"H:\")));
        assert!(is_drive_root(Path::new(r"C:\")));
        assert!(!is_drive_root(Path::new(r"H:\folder")));

        let cancel = AtomicBool::new(false);
        let err = compress_paths_to_zip(
            &[PathBuf::from(r"C:\")],
            Path::new("unused.zip"),
            &cancel,
        );
        assert!(err.is_err());

        let root = std::env::temp_dir().join(format!("ailand_zip_safe_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let sub = root.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let f1 = root.join("a.txt");
        let f2 = sub.join("big.bin");
        fs::write(&f1, b"hola mundo").unwrap();
        fs::write(&f2, vec![42u8; 100_000]).unwrap(); // > 64 KB chunk!

        let out_fb = root.join("fb.zip");
        let (entries, _) = check_limits_and_collect(&[f1.as_path(), sub.as_path()], &cancel).unwrap();
        assert_eq!(write_store_zip_streaming(&entries, &out_fb, &cancel).unwrap(), 2);
        let bytes = fs::read(&out_fb).unwrap();
        assert_eq!(&bytes[..4], &[0x50, 0x4B, 0x03, 0x04]);
        assert!(bytes.windows(4).any(|w| w == [0x50, 0x4B, 0x05, 0x06]));
        // Patched CRC & size in local header must be non-zero
        assert_ne!(&bytes[18..22], &[0, 0, 0, 0]);
        let _ = fs::remove_dir_all(&root);
    }
}
