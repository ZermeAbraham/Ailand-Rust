//! Zero-dependency ZIP archive creator for the Shelf (`tar.exe -a` DEFLATE on Win11,
//! with pure-Rust CRC-32 STORE ZIP fallback).

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Compresses files and directories into `out_zip`. Returns number of entries archived.
pub fn compress_paths_to_zip(paths: &[PathBuf], out_zip: &Path) -> Result<usize, String> {
    let valid: Vec<&Path> = paths.iter().map(PathBuf::as_path).filter(|p| p.exists()).collect();
    if valid.is_empty() {
        return Err("No hay archivos válidos para comprimir".into());
    }
    if let Some(parent) = out_zip.parent() {
        let _ = fs::create_dir_all(parent);
    }

    // Fast path: Windows 11 native bsdtar produces real DEFLATE ZIPs with zero external crates.
    if try_native_tar_zip(&valid, out_zip) {
        return Ok(valid.len());
    }
    let _ = fs::remove_file(out_zip);
    write_store_zip_fallback(&valid, out_zip)
}

fn try_native_tar_zip(paths: &[&Path], out_zip: &Path) -> bool {
    let mut cmd = Command::new("tar.exe");
    cmd.arg("-a").arg("-c").arg("-f").arg(out_zip);
    for p in paths {
        let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
            return false;
        };
        if parent.as_os_str().is_empty() {
            cmd.arg(name);
        } else {
            cmd.arg("-C").arg(parent).arg(name);
        }
    }
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.status()
        .is_ok_and(|st| st.success() && out_zip.metadata().is_ok_and(|m| m.len() >= 22))
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn collect_entries(
    base: &Path,
    rel_prefix: &str,
    out: &mut Vec<(String, PathBuf)>,
    used: &mut HashSet<String>,
) {
    if base.is_file() {
        let raw_name = if rel_prefix.is_empty() {
            base.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".into())
        } else {
            rel_prefix.to_string()
        };
        let unique = uniquify_name(raw_name, used);
        out.push((unique, base.to_path_buf()));
    } else if base.is_dir() {
        let dir_name = if rel_prefix.is_empty() {
            base.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "folder".into())
        } else {
            rel_prefix.to_string()
        };
        if let Ok(rd) = fs::read_dir(base) {
            for ent in rd.flatten() {
                let name = ent.file_name().to_string_lossy().into_owned();
                let next_rel = format!("{dir_name}/{name}");
                collect_entries(&ent.path(), &next_rel, out, used);
            }
        }
    }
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

fn write_store_zip_fallback(paths: &[&Path], out_zip: &Path) -> Result<usize, String> {
    let mut entries = Vec::new();
    let mut used = HashSet::new();
    for p in paths {
        collect_entries(p, "", &mut entries, &mut used);
    }
    if entries.is_empty() {
        return Err("Las carpetas seleccionadas están vacías".into());
    }
    let mut file = File::create(out_zip).map_err(|e| e.to_string())?;
    let mut central = Vec::new();
    let mut offset = 0u32;

    for (arc_name, disk_path) in &entries {
        let data = fs::read(disk_path).map_err(|e| e.to_string())?;
        let crc = crc32(&data);
        let size = data.len() as u32;
        let name_b = arc_name.as_bytes();
        let name_len = name_b.len() as u16;

        // Local file header (UTF-8 flag 0x0800, STORE method 0)
        file.write_all(&0x0403_4B50u32.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&20u16.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&0x0800u16.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&crc.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&size.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&size.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&name_len.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        file.write_all(name_b).map_err(|e| e.to_string())?;
        file.write_all(&data).map_err(|e| e.to_string())?;

        // Central directory entry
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

        offset = offset
            .saturating_add(30)
            .saturating_add(name_len as u32)
            .saturating_add(size);
    }

    let cd_size = central.len() as u32;
    let cd_off = offset;
    file.write_all(&central).map_err(|e| e.to_string())?;
    file.write_all(&0x0605_4B50u32.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
    file.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
    let count = entries.len() as u16;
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
    fn creates_valid_zip_with_file_and_folder() {
        let root = std::env::temp_dir().join(format!("ailand_zip_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let sub = root.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let f1 = root.join("a.txt");
        let f2 = sub.join("b.txt");
        fs::write(&f1, b"hola mundo").unwrap();
        fs::write(&f2, b"contenido").unwrap();

        let out_zip = root.join("out.zip");
        let count = compress_paths_to_zip(&[f1, sub], &out_zip).expect("zip ok");
        assert!(count >= 2);
        let bytes = fs::read(&out_zip).unwrap();
        assert_eq!(&bytes[..4], &[0x50, 0x4B, 0x03, 0x04]);
        assert!(bytes.windows(4).any(|w| w == [0x50, 0x4B, 0x05, 0x06]));

        let out_fb = root.join("fb.zip");
        let fb_paths = [root.join("a.txt")];
        let refs: Vec<&Path> = fb_paths.iter().map(PathBuf::as_path).collect();
        assert_eq!(write_store_zip_fallback(&refs, &out_fb).unwrap(), 1);
        let fb_bytes = fs::read(&out_fb).unwrap();
        assert_eq!(&fb_bytes[..4], &[0x50, 0x4B, 0x03, 0x04]);
        let _ = fs::remove_dir_all(&root);
    }
}
