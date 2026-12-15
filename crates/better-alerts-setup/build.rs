use std::path::PathBuf;
use std::process::Command;

fn find_rc_exe() -> Option<PathBuf> {
    let kits_bin = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(&kits_bin) {
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("x64").join("rc.exe"))
            .filter(|p| p.is_file())
            .collect();
        versions.sort();
        if let Some(latest) = versions.pop() {
            return Some(latest);
        }
    }
    None
}

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let manifest_path = manifest_dir.join("better-alerts-setup.manifest");
    let rc_path = manifest_dir.join("better-alerts-setup.rc");
    let workspace_root = manifest_dir.parent().unwrap().parent().unwrap();
    let ico_path = workspace_root.join("assets").join("better-alerts.ico");

    println!("cargo:rerun-if-changed={}", manifest_path.display());
    println!("cargo:rerun-if-changed={}", rc_path.display());
    println!("cargo:rerun-if-changed={}", ico_path.display());

    if std::env::var("CARGO_FEATURE_EMBED_PAYLOAD").is_ok() {
        let release_dir = workspace_root.join("target").join("release");
        println!(
            "cargo:rerun-if-changed={}",
            release_dir.join("alert_engine_host.dll").display()
        );
        println!(
            "cargo:rerun-if-changed={}",
            release_dir.join("backend_webview2_gpu.dll").display()
        );
    }

    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
        let res_path = out_dir.join("better-alerts-setup.res");
        let rc_exe = find_rc_exe().unwrap_or_else(|| PathBuf::from("rc.exe"));
        let status = Command::new(&rc_exe)
            .arg("/nologo")
            .arg("/fo")
            .arg(&res_path)
            .arg(&rc_path)
            .status()
            .unwrap_or_else(|e| panic!("Failed running {}: {e}", rc_exe.display()));
        assert!(status.success(), "rc.exe failed with {status}");

        println!("cargo:rustc-link-arg={}", res_path.display());
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg=/MANIFESTINPUT:{}",
            manifest_path.display()
        );
        println!("cargo:rustc-link-arg=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'");
    }
}
