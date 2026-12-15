use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let manifest_path = manifest_dir.join("better-alerts-setup.manifest");
    println!("cargo:rerun-if-changed={}", manifest_path.display());

    if std::env::var("CARGO_FEATURE_EMBED_PAYLOAD").is_ok() {
        let workspace_root = manifest_dir.parent().unwrap().parent().unwrap();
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
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg=/MANIFESTINPUT:{}",
            manifest_path.display()
        );
        println!("cargo:rustc-link-arg=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'");
    }
}
