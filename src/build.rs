#[cfg(feature = "desktop")]
mod desktop;

fn main() {
    compile_glass();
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

// Ship bytecode, not a runtime shader compiler or a shader cache on disk.
fn compile_glass() {
    use windows::{Win32::Graphics::Direct3D::Fxc::D3DCompile, core::s};
    const SOURCE: &[u8] = include_bytes!("src/render/backend/glass.hlsl");
    println!("cargo:rerun-if-changed=src/render/backend/glass.hlsl");
    let mut code = None;
    let mut errors = None;
    let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("glass.cso");
    unsafe {
        let result = D3DCompile(
            SOURCE.as_ptr().cast(),
            SOURCE.len(),
            s!("glass.hlsl"),
            None,
            None,
            s!("main"),
            s!("cs_5_0"),
            0,
            0,
            &mut code,
            Some(&mut errors),
        );
        if let Some(log) = errors {
            let bytes =
                std::slice::from_raw_parts(log.GetBufferPointer().cast(), log.GetBufferSize());
            eprintln!("{}", String::from_utf8_lossy(bytes));
        }
        result.expect("glass compute shader");
        let blob = code.unwrap();
        let bytes =
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        std::fs::write(output, bytes).unwrap();
    }
}
