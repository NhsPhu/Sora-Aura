use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=../../assets/themes/tokens.json");
    println!("cargo:rerun-if-changed=../../assets/icons/sora_ui.rc");
    println!("cargo:rerun-if-changed=../../assets/icons/SoraAura.ico");
    println!("cargo:rerun-if-changed=../../assets/icons/sora_aura_256.png");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_os != "windows" || target_env != "msvc" {
        return;
    }

    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));
    let manifest_path = manifest_dir.join("app.manifest");
    if manifest_path.is_file() {
        println!("cargo:rustc-link-arg-bin=SoraAura=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=SoraAura=/MANIFESTINPUT:{}",
            manifest_path.display()
        );
        println!("cargo:rustc-link-arg-bin=SoraAura=/MANIFESTUAC:NO");
    }

    let icons_dir = manifest_dir.join("..").join("..").join("assets").join("icons");
    let rc_path = icons_dir.join("sora_ui.rc");
    embed_win32_resource("SoraAura", &icons_dir, &rc_path);
}

fn embed_win32_resource(bin_name: &str, icons_dir: &Path, rc_path: &Path) {
    if !rc_path.is_file() {
        println!(
            "cargo:warning=Resource script missing at {}; skipping icon/VERSIONINFO embed",
            rc_path.display()
        );
        return;
    }

    let Some(rc_exe) = find_rc_exe() else {
        println!(
            "cargo:warning=rc.exe not found on PATH or Windows 10 SDK; skipping icon/VERSIONINFO embed for {bin_name}"
        );
        return;
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let res_path = out_dir.join("app.res");

    let output = match Command::new(&rc_exe)
        .current_dir(icons_dir)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(rc_path)
        .output()
    {
        Ok(out) => out,
        Err(err) => {
            println!(
                "cargo:warning=Failed to invoke rc.exe ({}): {err}; skipping icon/VERSIONINFO embed",
                rc_exe.display()
            );
            return;
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        panic!(
            "rc.exe failed compiling {} (exit {:?})\nstdout: {}\nstderr: {}",
            rc_path.display(),
            output.status.code(),
            stdout.trim(),
            stderr.trim()
        );
    }

    println!("cargo:rustc-link-arg-bin={bin_name}={}", res_path.display());
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };

    let sdk_roots = [
        PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin"),
        PathBuf::from(r"C:\Program Files\Windows Kits\10\bin"),
    ];

    for root in &sdk_roots {
        if let Some(found) = find_newest_sdk_rc(root, arch) {
            return Some(found);
        }
        let unversioned = root.join(arch).join("rc.exe");
        if unversioned.is_file() {
            return Some(unversioned);
        }
    }

    None
}

fn find_newest_sdk_rc(bin_root: &Path, arch: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(bin_root).ok()?;
    let mut versioned: Vec<(Vec<u32>, PathBuf)> = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let parts: Option<Vec<u32>> = name.split('.').map(|s| s.parse::<u32>().ok()).collect();
        if let Some(ver) = parts {
            let candidate = path.join(arch).join("rc.exe");
            if candidate.is_file() {
                versioned.push((ver, candidate));
            }
        }
    }

    versioned.sort_by(|a, b| b.0.cmp(&a.0));
    versioned.into_iter().next().map(|(_, p)| p)
}
