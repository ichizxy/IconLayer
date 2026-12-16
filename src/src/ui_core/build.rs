//! Ordered packages shared with Get-MotionDesign.ps1. The first two packages
//! retain their original storage keys and preview shortcuts.
use std::{collections::HashSet, env, fmt::Write, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=designs.tsv");
    let mut rows = include_str!("designs.tsv").lines();
    assert_eq!(rows.next(), Some("theme\tid\tlabel\twallpaper_blur"));
    assert!(
        (2..=9).contains(&rows.clone().count()),
        "Expected 2–9 theme packages"
    );

    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    let mut labels = HashSet::new();
    let mut packages = Vec::new();
    let mut designs = Vec::new();
    let mut modules = String::new();
    let mut package_arms = String::new();
    let mut design_arms = String::new();
    let themes = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("themes");
    for (index, row) in rows.enumerate() {
        let fields = row.split('\t').collect::<Vec<_>>();
        let &[name, id, label, blur] = fields.as_slice() else {
            panic!("Expected four fields in designs.tsv: {row}");
        };
        assert!(
            name.starts_with(|c: char| c.is_ascii_uppercase())
                && name.bytes().all(|b| b.is_ascii_alphanumeric())
                && !matches!(name, "Self" | "ALL")
                && names.insert(name.to_ascii_lowercase())
                && id.starts_with(|c: char| c.is_ascii_lowercase())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                && !matches!(id, "day" | "night" | "builtin" | "custom" | "beautified")
                && ids.insert(id)
                && !label.trim().is_empty()
                && labels.insert(label),
            "Invalid or duplicate theme in designs.tsv: {row}"
        );
        let blur = blur
            .parse::<bool>()
            .expect("wallpaper_blur must be true or false");
        let path = themes.join(format!("{id}.rs"));
        assert!(path.is_file(), "Missing theme package: themes/{id}.rs");
        writeln!(modules, "#[path = {path:?}] mod theme_{id};").unwrap();
        packages.push(name);

        let mut register = |variant: String, key: String, title: String, definition: String| {
            writeln!(
                design_arms,
                "Self::{variant} => Registration {{
                    theme: Theme::{name}, id: {key:?}, label: {title:?}, definition: &{definition},
                }},"
            )
            .unwrap();
            designs.push(variant);
        };
        let (day, night) = match index {
            0 => {
                assert_eq!((name, id), ("Default", "default"));
                ("Day".to_string(), "Night".to_string())
            }
            1 => {
                assert_eq!((name, id, blur), ("Native", "native", false));
                register(
                    name.into(),
                    id.into(),
                    label.into(),
                    "theme_native::THEME".into(),
                );
                (name.to_string(), name.to_string())
            }
            _ => (format!("{name}Day"), format!("{name}Night")),
        };
        if index != 1 {
            for (variant, suffix, scheme, title) in [
                (&day, "day", "Light", "白天"),
                (&night, "night", "Dark", "黑夜"),
            ] {
                // A fixed suffix and unique prefix keep both key spaces injective.
                let (key, title) = if index == 0 {
                    (suffix.into(), title.into())
                } else {
                    (format!("{id}_{suffix}"), format!("{label}{title}"))
                };
                let slot = suffix.to_ascii_uppercase();
                register(
                    variant.clone(),
                    key,
                    title,
                    format!(
                        "ThemeDefinition {{ scheme: Some(ColorScheme::{scheme}), ..theme_{id}::{slot} }}"
                    ),
                );
            }
        }
        writeln!(
            package_arms,
            "Self::{name} => Package {{
                id: {id:?}, label: {label:?}, day: Design::{day}, night: Design::{night},
                capabilities: Capabilities {{ wallpaper_blur: {blur} }},
            }},"
        )
        .unwrap();
    }
    let code = format!(
        "{modules}
        const _: () = assert!(theme_native::THEME.scheme.is_none() && theme_native::THEME.menu.is_none());
        /// A package in the settings picker.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Theme {{ {} }}
        impl Theme {{
            pub const ALL: [Self; {}] = [Self::{}];
            const fn package(self) -> Package {{ match self {{ {package_arms} }} }}
        }}
        /// A resolved selection for storage, rendering and comparison.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Design {{ {} }}
        impl Design {{
            pub const ALL: [Self; {}] = [Self::{}];
            const fn registration(self) -> Registration {{ match self {{ {design_arms} }} }}
        }}",
        packages.join(", "), packages.len(), packages.join(", Self::"),
        designs.join(", "), designs.len(), designs.join(", Self::"),
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("designs.rs"), code).unwrap();
}
