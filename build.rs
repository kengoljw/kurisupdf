//! 用 Windows SDK 的 `rc.exe` 把 `assets/icon.ico` 嵌进 exe 资源；找不到 SDK 时跳过。

use std::path::PathBuf;
use std::process::Command;

/// 找 rc.exe：先 PATH，再 Windows Kits 最大版本。
fn find_rc() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut best: Option<(Vec<u32>, PathBuf)> = None;
    for entry in std::fs::read_dir(&kits).ok()?.flatten() {
        let dir = entry.path();
        let Some(name) = dir.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let ver: Vec<u32> = name
            .split('.')
            .filter_map(|p| p.parse::<u32>().ok())
            .collect();
        if ver.is_empty() {
            continue;
        }
        for sub in ["x64", "x86"] {
            let candidate = dir.join(sub).join("rc.exe");
            if candidate.exists() && best.as_ref().map(|(v, _)| ver > *v).unwrap_or(true) {
                best = Some((ver.clone(), candidate));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/app_icon.rc");

    // 仅 MSVC 目标使用 .res
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if env != "msvc" {
        return;
    }
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let Some(rc) = find_rc() else {
        println!("cargo:warning=没找到 rc.exe（Windows SDK），exe 将没有图标资源");
        return;
    };
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let res = out_dir.join("app_icon.res");
    let status = Command::new(&rc)
        .current_dir(&manifest)
        .arg("/nologo")
        .arg(format!("/fo{}", res.display()))
        .arg("assets/app_icon.rc")
        .status();
    match status {
        Ok(s) if s.success() && res.exists() => {
            println!("cargo:rustc-link-arg={}", res.display());
        }
        _ => println!("cargo:warning=rc.exe 编译图标失败，exe 将没有图标资源"),
    }
}
