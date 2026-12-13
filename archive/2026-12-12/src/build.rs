use std::{env, fs, path::PathBuf};

fn main() {
    let dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let manifest = dir.join("app.manifest");
    let art = dir.join("engine/assets/desktop.ico");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rerun-if-changed={}", art.display());
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let icon = fs::read(art).expect("read application artwork");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("desktop-drawing.res");
    fs::write(&output, icon_resources(&icon)).expect("write executable icon resources");
    println!(
        "cargo:rustc-link-arg-bin=desktop-drawing={}",
        output.display()
    );
    // Unit fixtures also create the production per-monitor layered child windows.
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
}

fn icon_resources(ico: &[u8]) -> Vec<u8> {
    let header = ico.get(..6).expect("ICO header");
    assert_eq!(&header[..4], &[0, 0, 1, 0], "ICO file type");
    let count = u16::from_le_bytes(header[4..6].try_into().unwrap());
    let mut group = header.to_vec();
    let mut output = Vec::new();
    // An MSVC .res starts with a null record, followed by image resources
    // and an RT_GROUP_ICON pointing to them (the executable's first icon).
    put_resource(&mut output, 0, 0, &[]);
    for i in 0..count {
        let start = 6 + usize::from(i) * 16;
        let entry = ico.get(start..start + 16).expect("ICO image entry");
        let length = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        let end = offset.checked_add(length).expect("ICO image bounds");
        let pixels = ico.get(offset..end).expect("ICO image bytes");
        let id = i + 1;
        put_resource(&mut output, 3, id, pixels);
        group.extend_from_slice(&entry[..12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    put_resource(&mut output, 14, 1, &group);
    output
}

fn put_resource(output: &mut Vec<u8>, kind: u16, name: u16, bytes: &[u8]) {
    output.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_le_bytes());
    output.extend_from_slice(&32u32.to_le_bytes());
    output.extend_from_slice(&u16::MAX.to_le_bytes());
    output.extend_from_slice(&kind.to_le_bytes());
    output.extend_from_slice(&u16::MAX.to_le_bytes());
    output.extend_from_slice(&name.to_le_bytes());
    output.extend_from_slice(&[0; 16]);
    output.extend_from_slice(bytes);
    output.resize(output.len().next_multiple_of(4), 0);
}
