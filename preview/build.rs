use std::path::PathBuf;

fn main() {
    let dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let root = dir.parent().expect("preview is a workspace member");
    println!("cargo:rustc-env=DESKTOP_EXPERIMENT_ROOT={}", root.display());
    let manifest = root.join("app.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // The layered child windows require the same OS/DPI manifest as
        // before the examples moved out of the legacy package.
        println!("cargo:rustc-link-arg-examples=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-examples=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
