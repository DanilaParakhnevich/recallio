//! Embeds the Windows icon and version resource into the executable so that
//! Explorer, the taskbar and Task Manager show Recallio's own icon and name
//! instead of generic metadata.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon.png");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let version_numbers: Vec<String> = version
        .split('.')
        .take(4)
        .map(|p| {
            p.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
        })
        .map(|p| if p.is_empty() { "0".to_string() } else { p })
        .collect();
    let mut nums = version_numbers;
    while nums.len() < 4 {
        nums.push("0".to_string());
    }
    let version_comma = nums.join(",");
    let icon = manifest.join("assets").join("icon.ico");
    let icon_escaped = icon.display().to_string().replace('\\', "\\\\");

    let rc_path = out_dir.join("recallio.rc");
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {vnum}
PRODUCTVERSION {vnum}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "Recallio"
            VALUE "FileDescription", "Recallio"
            VALUE "FileVersion", "{ver}"
            VALUE "InternalName", "recallio"
            VALUE "OriginalFilename", "recallio.exe"
            VALUE "ProductName", "Recallio"
            VALUE "ProductVersion", "{ver}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#,
        icon = icon_escaped,
        vnum = version_comma,
        ver = version
    );
    if std::fs::write(&rc_path, rc).is_err() {
        return;
    }

    let Some(rc_exe) = find_rc() else {
        println!("cargo:warning=rc.exe not found; skipping Windows icon and version resource");
        return;
    };

    let res_path = out_dir.join("recallio.res");
    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .current_dir(&manifest)
        .status();
    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg-bin=recallio={}", res_path.display());
        }
        Ok(s) => println!(
            "cargo:warning=rc.exe failed ({s}); Windows icon and version resource not embedded"
        ),
        Err(e) => println!(
            "cargo:warning=could not run rc.exe ({e}); Windows icon and version resource not embedded"
        ),
    }
}

/// Locate `rc.exe`: honour `RC`, otherwise scan the Windows SDK versions for
/// the architecture being built.
fn find_rc() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("RC") {
        let p = PathBuf::from(explicit);
        if p.exists() {
            return Some(p);
        }
    }
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "x64",
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };
    let roots = [
        "C:\\Program Files (x86)\\Windows Kits\\10\\bin",
        "C:\\Program Files\\Windows Kits\\10\\bin",
    ];
    let mut versions: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let key: Vec<u32> = path
                .file_name()
                .map(|n| {
                    n.to_string_lossy()
                        .split('.')
                        .map(|p| p.parse::<u32>().unwrap_or(0))
                        .collect()
                })
                .unwrap_or_default();
            versions.push((key, path));
        }
    }
    versions.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, dir) in versions {
        for candidate_arch in [arch, "x64", "x86"] {
            let rc = dir.join(candidate_arch).join("rc.exe");
            if Path::new(&rc).exists() {
                return Some(rc);
            }
        }
    }
    None
}
