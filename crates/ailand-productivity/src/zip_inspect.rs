//! Pure-Rust ZIP Central Directory inspector and absolute `System32\tar.exe` resolver.
//! Enforces entry count, cumulative uncompressed byte limits, symlink rejection, and safe paths
//! before any archive is handed to `tar.exe`.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

use crate::zip_extract::{is_safe_archive_entry, MAX_UNZIP_ENTRIES, MAX_UNZIP_TOTAL_BYTES};

const EOCD_SIG: u32 = 0x0605_4B50;
const CD_SIG: u32 = 0x0201_4B50;
const MAX_EOCD_SEARCH: u64 = 65_535 + 22;
const UNIX_S_IFMT: u32 = 0o170000;
const UNIX_S_IFLNK: u32 = 0o120000;

/// Resolves `%SystemRoot%\System32\tar.exe` explicitly (never relies on `PATH` or CWD).
pub fn system32_tar_path() -> PathBuf {
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if len > 0 && len < buf.len() {
        let dir = String::from_utf16_lossy(&buf[..len]);
        return PathBuf::from(dir).join("tar.exe");
    }
    PathBuf::from(r"C:\Windows\System32\tar.exe")
}

fn read_u16_le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn read_u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// Validates a `.zip` file's Central Directory directly in Rust before extraction:
/// - rejects missing/invalid ZIP EOCD (`PK\x05\x06`) or non-ZIP disguised archives
/// - rejects ZIP64 sentinel sizes (`0xFFFF_FFFF`) / cumulative uncompressed > `MAX_UNZIP_TOTAL_BYTES`
/// - rejects entry counts > `MAX_UNZIP_ENTRIES`
/// - rejects Unix symlink entries (`0o120000`)
/// - validates every filename with `is_safe_archive_entry`
pub fn inspect_zip_central_directory(zip_path: &Path) -> Result<usize, String> {
    let mut f = File::open(zip_path).map_err(|e| format!("No se pudo abrir ZIP: {e}"))?;
    let file_len = f
        .metadata()
        .map_err(|e| format!("No se pudo leer tamaño del ZIP: {e}"))?
        .len();
    if file_len < 22 {
        return Err("Archivo ZIP inválido o truncado".into());
    }
    let tail_len = file_len.min(MAX_EOCD_SEARCH) as usize;
    let tail_start = file_len - tail_len as u64;
    f.seek(SeekFrom::Start(tail_start))
        .map_err(|e| format!("Error leyendo índice ZIP: {e}"))?;
    let mut tail = vec![0u8; tail_len];
    f.read_exact(&mut tail)
        .map_err(|e| format!("Error leyendo cola ZIP: {e}"))?;

    let mut eocd_off = None;
    for i in (0..=tail.len().saturating_sub(22)).rev() {
        if read_u32_le(&tail, i) == EOCD_SIG {
            let comment_len = read_u16_le(&tail, i + 20) as usize;
            if i + 22 + comment_len == tail.len() {
                eocd_off = Some(i);
                break;
            }
        }
    }
    let off = eocd_off.ok_or_else(|| "El archivo no tiene índice ZIP válido (EOCD)".to_string())?;
    let entry_count = read_u16_le(&tail, off + 10) as usize;
    let cd_size = read_u32_le(&tail, off + 12) as u64;
    let cd_offset = read_u32_le(&tail, off + 16) as u64;
    if entry_count == 0 {
        return Err("El archivo ZIP está vacío".into());
    }
    if entry_count > MAX_UNZIP_ENTRIES {
        return Err(format!("El ZIP excede el límite de {MAX_UNZIP_ENTRIES} archivos"));
    }
    if cd_offset == u32::MAX as u64 || cd_size == u32::MAX as u64 {
        return Err("Archivos ZIP64 no están permitidos por seguridad".into());
    }
    if cd_offset.saturating_add(cd_size) > file_len || cd_size > 16 * 1024 * 1024 {
        return Err("Índice central ZIP inválido o demasiado grande".into());
    }

    f.seek(SeekFrom::Start(cd_offset))
        .map_err(|e| format!("Error leyendo directorio central ZIP: {e}"))?;
    let mut cd = vec![0u8; cd_size as usize];
    f.read_exact(&mut cd)
        .map_err(|e| format!("Error leyendo entradas ZIP: {e}"))?;

    let mut pos = 0usize;
    let mut total_uncompressed = 0u64;
    let mut seen = 0usize;
    while seen < entry_count {
        if pos + 46 > cd.len() || read_u32_le(&cd, pos) != CD_SIG {
            return Err("Entrada de directorio central ZIP corrupta".into());
        }
        let uncomp_size = read_u32_le(&cd, pos + 24) as u64;
        let name_len = read_u16_le(&cd, pos + 28) as usize;
        let extra_len = read_u16_le(&cd, pos + 30) as usize;
        let comment_len = read_u16_le(&cd, pos + 32) as usize;
        let ext_attr = read_u32_le(&cd, pos + 38);
        let name_start = pos + 46;
        let name_end = name_start.saturating_add(name_len);
        if name_end > cd.len() {
            return Err("Nombre de entrada ZIP truncado".into());
        }
        if ((ext_attr >> 16) & UNIX_S_IFMT) == UNIX_S_IFLNK {
            return Err("El ZIP contiene enlaces simbólicos no permitidos".into());
        }
        if uncomp_size == u32::MAX as u64 {
            return Err("Tamaño ZIP64 no permitido por seguridad".into());
        }
        total_uncompressed = total_uncompressed
            .checked_add(uncomp_size)
            .ok_or_else(|| "El tamaño descomprimido excede el límite permitido".to_string())?;
        if total_uncompressed > MAX_UNZIP_TOTAL_BYTES {
            return Err(format!(
                "El ZIP descomprimido excede el límite de {} MB",
                MAX_UNZIP_TOTAL_BYTES / (1024 * 1024)
            ));
        }
        let name = String::from_utf8_lossy(&cd[name_start..name_end]);
        if !is_safe_archive_entry(&name) {
            return Err(format!("Ruta insegura detectada en ZIP: {name}"));
        }
        pos = name_end
            .saturating_add(extra_len)
            .saturating_add(comment_len);
        seen += 1;
    }
    Ok(seen)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn build_synthetic_zip(name: &str, uncomp_size: u32, ext_attr: u32) -> Vec<u8> {
        let nb = name.as_bytes();
        let mut cd = Vec::new();
        cd.extend_from_slice(&CD_SIG.to_le_bytes());
        cd.extend_from_slice(&0x0314u16.to_le_bytes()); // made by Unix
        cd.extend_from_slice(&20u16.to_le_bytes()); // needed
        cd.extend_from_slice(&0u16.to_le_bytes()); // flags
        cd.extend_from_slice(&0u16.to_le_bytes()); // method
        cd.extend_from_slice(&0u16.to_le_bytes()); // time
        cd.extend_from_slice(&0u16.to_le_bytes()); // date
        cd.extend_from_slice(&0u32.to_le_bytes()); // crc
        cd.extend_from_slice(&1u32.to_le_bytes()); // csize
        cd.extend_from_slice(&uncomp_size.to_le_bytes()); // usize
        cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes()); // extra
        cd.extend_from_slice(&0u16.to_le_bytes()); // comment
        cd.extend_from_slice(&0u16.to_le_bytes()); // disk
        cd.extend_from_slice(&0u16.to_le_bytes()); // iattr
        cd.extend_from_slice(&ext_attr.to_le_bytes()); // eattr
        cd.extend_from_slice(&0u32.to_le_bytes()); // offset
        cd.extend_from_slice(nb);

        let mut out = cd.clone();
        out.extend_from_slice(&EOCD_SIG.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn rejects_zip_bomb_and_symlink_central_dir_entries() {
        let dir = std::env::temp_dir().join(format!("ailand_zip_inspect_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let bomb = dir.join("bomb.zip");
        File::create(&bomb)
            .unwrap()
            .write_all(&build_synthetic_zip("big.bin", (MAX_UNZIP_TOTAL_BYTES + 1) as u32, 0))
            .unwrap();
        assert!(inspect_zip_central_directory(&bomb).is_err());

        let sym = dir.join("sym.zip");
        File::create(&sym)
            .unwrap()
            .write_all(&build_synthetic_zip("link.txt", 12, UNIX_S_IFLNK << 16))
            .unwrap();
        assert!(inspect_zip_central_directory(&sym).is_err());

        let ok = dir.join("ok.zip");
        File::create(&ok)
            .unwrap()
            .write_all(&build_synthetic_zip("docs/a.txt", 12, 0o100644u32 << 16))
            .unwrap();
        assert_eq!(inspect_zip_central_directory(&ok).unwrap(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
