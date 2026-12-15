#[cfg(feature = "desktop")]
mod desktop;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        #[cfg(feature = "desktop")]
        desktop::resources();

        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}/app.manifest",
            env!("CARGO_MANIFEST_DIR")
        );
    }
}
