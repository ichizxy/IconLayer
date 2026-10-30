use super::*;

// Three deliberately different frames catch the original regression: stretching
// a 32px red icon can never produce the green high-resolution frame.
#[test]
fn shell_uses_large_frame_at_physical_dpi_sizes() {
    let _sta = crate::platform::windows::shell::WindowsShell::create().unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test/output");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join(format!("resolution-{}.ico", std::process::id()));
    let frames: Vec<_> = [(32u32, 0xffff0000u32), (48, 0xff0000ff), (256, 0xff00ff00)]
        .into_iter()
        .map(|(edge, color)| {
            let mut data = Vec::new();
            data.extend(40u32.to_le_bytes());
            data.extend(edge.to_le_bytes());
            data.extend((edge * 2).to_le_bytes());
            data.extend(1u16.to_le_bytes());
            data.extend(32u16.to_le_bytes());
            data.extend([0; 24]);
            for y in 0..edge {
                for x in 0..edge {
                    let pixel =
                        if x < edge / 8 || y < edge / 8 || x >= edge * 7 / 8 || y >= edge * 7 / 8 {
                            0
                        } else if y < edge / 3 {
                            (color & 0x00ffffff) | 0x80000000
                        } else {
                            color
                        };
                    data.extend(pixel.to_le_bytes());
                }
            }
            data.resize(data.len() + (edge.div_ceil(32) * 4 * edge) as usize, 0);
            (edge, data)
        })
        .collect();
    let mut ico = vec![0, 0, 1, 0, 3, 0];
    let mut offset = 6 + 16 * frames.len() as u32;
    for (edge, data) in &frames {
        ico.extend([*edge as u8, *edge as u8, 0, 0]);
        ico.extend(1u16.to_le_bytes());
        ico.extend(32u16.to_le_bytes());
        ico.extend((data.len() as u32).to_le_bytes());
        ico.extend(offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in frames {
        ico.extend(data);
    }
    std::fs::write(&path, ico).unwrap();
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _fixture = Fixture(path.clone());
    // .ico file associations may display an editor's icon. A shortcut's
    // explicit icon location reliably selects our multi-resolution resource.
    use windows::core::Interface;
    let link_path = path.with_extension("lnk");
    let _link_fixture = Fixture(link_path.clone());
    let native_icon = crate::platform::windows::shell::native_path(&path);
    let native = crate::platform::windows::shell::native_path(&link_path);
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        let target = crate::platform::windows::shell::native_path(
            &root
                .parent()
                .unwrap()
                .join("fixtures/sample-desktop/计划.txt"),
        );
        link.SetPath(PCWSTR(target.as_ptr())).unwrap();
        link.SetIconLocation(PCWSTR(native_icon.as_ptr()), 0)
            .unwrap();
        link.cast::<IPersistFile>()
            .unwrap()
            .Save(PCWSTR(native.as_ptr()), true)
            .unwrap();
    }
    for size in [48, 72, 96, 144, 192, 256] {
        let image = load_path(native.as_ptr(), size).unwrap();
        assert_eq!(image.pixels.len(), (size * size) as usize);
        assert_eq!(
            image.pixels[(size * (size / 2) + size / 2) as usize],
            if size == 48 { 0xff0000ff } else { 0xff00ff00 },
            "{size}px request must use the high-resolution frame"
        );
        assert_eq!(
            image.pixels[0], 0,
            "transparent corners must stay transparent"
        );
        assert!(
            image
                .pixels
                .iter()
                .all(|p| (0..3).all(|c| (p >> (8 * c)) & 255 <= p >> 24))
        );
        if size == 256 {
            assert_eq!(
                image.pixels[(size * (size * 3 / 4) + size / 2) as usize],
                0x80008000,
                "straight alpha must be premultiplied exactly once"
            );
        }
        // Exercise the production entry points as well: paths and namespace
        // PIDLs must select the same source instead of silently using fallback.
        assert_eq!(
            super::super::load(&link_path, size).unwrap().pixels,
            image.pixels
        );
        unsafe {
            let item: IShellItem =
                SHCreateItemFromParsingName(PCWSTR(native.as_ptr()), None).unwrap();
            let pidl = SHGetIDListFromObject(&item).unwrap();
            let loaded = super::super::load_pidl(pidl.cast(), size);
            CoTaskMemFree(Some(pidl.cast()));
            assert_eq!(loaded.unwrap().pixels, image.pixels);
        }
    }
}
