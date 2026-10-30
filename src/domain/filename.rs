//! A rename is one leaf component, never an implicit move or stream operation.
/// EDIT uses UTF-16 offsets. File renames select the stem, folders the full name.
pub fn selection_end(name: &str, directory: bool) -> usize {
    let selected = if directory {
        name
    } else {
        name.rsplit_once('.')
            .filter(|(stem, _)| !stem.is_empty())
            .map_or(name, |(stem, _)| stem)
    };
    selected.encode_utf16().count()
}
pub fn validate(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.encode_utf16().count() > 255
        || name.ends_with([' ', '.'])
        || name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
    {
        return Err(
            "名称不能为空、超过 255 个 UTF-16 单元、包含路径/保留字符或以空格/句点结尾".into(),
        );
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    }) {
        return Err("名称是 Windows 保留设备名".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_selection_excludes_only_final_extension_and_counts_utf16() {
        assert_eq!(selection_end("中文😀.txt", false), 4);
        assert_eq!(selection_end("archive.tar.gz", false), 11);
        assert_eq!(selection_end(".gitignore", false), 10);
        assert_eq!(selection_end("folder.v1", true), 9);
        assert_eq!(selection_end("无扩展名", false), 4);
    }
    #[test]
    fn leaf_names_preserve_unicode_and_reject_path_stream_device_and_truncation() {
        for name in ["中文 文档.txt", ".gitignore", "emoji😀.txt", "COM10.txt"] {
            assert!(validate(name).is_ok());
        }
        for name in [
            "",
            ".",
            "..",
            "../x",
            "a\\b",
            "a:b",
            "a\0b",
            "a.",
            "a ",
            "CON.txt",
            "com1",
            "LPT².txt",
            "NUL .txt",
            "a?b",
        ] {
            assert!(validate(name).is_err(), "{name}");
        }
        assert!(validate(&"😀".repeat(128)).is_err());
        assert!(validate(&"中".repeat(255)).is_ok());
    }
}
