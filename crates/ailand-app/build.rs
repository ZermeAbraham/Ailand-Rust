//! Optional Windows resource embedding for `assets/ailand.ico`.
//! Searches PATH, Windows Kits SDK directories, and `llvm-rc.exe`, emitting a
//! `cargo:warning=` when unavailable instead of failing silently.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc_tool() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = fs::read_dir(kits_bin) {
        let mut candidates: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .map(|p| p.join("x64").join("rc.exe"))
            .filter(|p| p.is_file())
            .collect();
        candidates.sort();
        if let Some(newest) = candidates.pop() {
            return Some(newest);
        }
    }
    if Command::new("llvm-rc.exe").arg("--version").output().is_ok() {
        return Some(PathBuf::from("llvm-rc.exe"));
    }
    None
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let ico = manifest_dir.join("../../assets/ailand.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    if !ico.is_file() {
        println!("cargo:warning=assets/ailand.ico no encontrado; el ejecutable se compilará sin icono.");
        return;
    }
    let Some(rc_tool) = find_rc_tool() else {
        println!("cargo:warning=rc.exe/llvm-rc.exe no encontrado; assets/ailand.ico no se incrustó en el ejecutable.");
        return;
    };
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
    let rc_path = out_dir.join("ailand.rc");
    let res_path = out_dir.join("ailand.res");
    let ico_escaped = ico.to_string_lossy().replace('\\', "\\\\");
    if let Err(err) = fs::write(&rc_path, format!("1 ICON \"{ico_escaped}\"\n")) {
        println!("cargo:warning=No se pudo escribir ailand.rc: {err}");
        return;
    }
    let is_llvm = rc_tool
        .file_name()
        .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains("llvm-rc"));
    let mut cmd = Command::new(&rc_tool);
    if is_llvm {
        cmd.args(["/fo"]).arg(&res_path).arg(&rc_path);
    } else {
        cmd.args(["/nologo", "/fo"]).arg(&res_path).arg(&rc_path);
    }
    match cmd.status() {
        Ok(st) if st.success() && res_path.is_file() => {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        }
        Ok(st) => {
            println!("cargo:warning=Fallo al compilar ailand.ico con {} (exit={st}).", rc_tool.display());
        }
        Err(err) => {
            println!("cargo:warning=No se pudo ejecutar {}: {err}", rc_tool.display());
        }
    }
}
