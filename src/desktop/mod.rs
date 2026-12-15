//! Resources for the standalone executable. The CLI needs no resource compiler.
#[path = "../src/app_icon.rs"]
mod app_icon;

use image::codecs::ico::{IcoEncoder, IcoFrame};
use std::{env, fs, io::ErrorKind, path::Path, process::Command};

fn write_icon(out: &Path) {
    let frames = [16, 20, 24, 32, 40, 48, 64, 128, 256].map(|size| {
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for i in 0..size * size {
            let [b, g, r, a] = app_icon::pixel(i % size, i / size, size).to_le_bytes();
            // PNG stores straight alpha, unlike the tray DIB.
            let channel = |v| (u16::from(v) * 255 / u16::from(a.max(1))) as u8;
            rgba.extend([channel(r), channel(g), channel(b), a]);
        }
        IcoFrame::as_png(
            &rgba,
            size as u32,
            size as u32,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap()
    });
    IcoEncoder::new(fs::File::create(out.join("IconLayer.ico")).unwrap())
        .encode_images(&frames)
        .unwrap();
}

pub fn resources() {
    for file in [
        "src/app_icon.rs",
        "desktop/mod.rs",
        "desktop/IconLayer.rc",
        "desktop/Crates.txt",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    let out = env::var_os("OUT_DIR").unwrap();
    let out = Path::new(&out);
    write_icon(out);
    fs::copy("desktop/Crates.txt", out.join("Crates.txt")).unwrap();
    let root = Command::new(env::var_os("RUSTC").unwrap())
        .args(["--print", "sysroot"])
        .output()
        .unwrap();
    let root = String::from_utf8(root.stdout).unwrap();
    let notices = Path::new(root.trim()).join("share/doc/rust/COPYRIGHT-library.html");
    fs::copy(notices, out.join("Rust.html")).expect("Rust standard library notices (rust-docs)");

    let version = env!("CARGO_PKG_VERSION");
    let rc = include_str!("IconLayer.rc")
        .replace("@VERSION@", version)
        .replace(
            "@WORDS@",
            &format!(
                "{},{},{},0",
                env!("CARGO_PKG_VERSION_MAJOR"),
                env!("CARGO_PKG_VERSION_MINOR"),
                env!("CARGO_PKG_VERSION_PATCH")
            ),
        );
    fs::write(out.join("IconLayer.rc"), rc).unwrap();
    let compile = |tool| {
        Command::new(tool)
            .current_dir(out)
            .args(["/fo", "IconLayer.res", "IconLayer.rc"])
            .status()
    };
    let status = match compile("rc.exe") {
        Err(e) if e.kind() == ErrorKind::NotFound => compile("llvm-rc.exe"),
        result => result,
    }
    .expect("Install the Windows SDK resource compiler or llvm-rc");
    assert!(status.success(), "Failed to compile IconLayer.rc");
    println!(
        "cargo:rustc-link-arg-bin=icon-layer={}",
        out.join("IconLayer.res").display()
    );
}
