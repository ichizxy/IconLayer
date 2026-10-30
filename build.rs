fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("app.manifest");
        println!("cargo:rustc-link-arg-bin=desktop-organizer=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=desktop-organizer=/MANIFESTINPUT:{}",
            manifest.display()
        );
        // The real-desktop experiment uses layered child windows, which require
        // an OS compatibility manifest too. Keep its DPI behavior aligned with
        // the application rather than silently using the example's defaults.
        println!("cargo:rustc-link-arg-examples=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-examples=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
