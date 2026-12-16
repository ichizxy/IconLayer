//! Share the ordered registry with PowerShell without parsing Rust or loading
//! files at runtime. Only identifiers and typed values become Rust source.
use std::{env, fmt::Write, fs, path::PathBuf};

fn identifier(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn main() {
    println!("cargo:rerun-if-changed=designs.tsv");
    let mut rows = include_str!("designs.tsv").lines();
    assert_eq!(rows.next(), Some("variant\tid\tlabel\twallpaper_blur"));
    let mut variants = Vec::<&str>::new();
    let mut ids = Vec::new();
    let mut all = Vec::new();
    let mut arms = String::new();
    for row in rows {
        let fields = row.split('\t').collect::<Vec<_>>();
        let &[variant, id, label, blur] = fields.as_slice() else {
            panic!("Expected four fields in designs.tsv: {row}");
        };
        assert!(identifier(variant), "{row}");
        assert!(
            !variants
                .iter()
                .any(|name| name.eq_ignore_ascii_case(variant)),
            "Ambiguous -Design name in designs.tsv: {variant}"
        );
        assert!(
            id.starts_with(|c: char| c.is_ascii_lowercase())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                && !ids.contains(&id)
                && !label.trim().is_empty(),
            "Invalid or duplicate design in designs.tsv: {row}"
        );
        ids.push(id);
        variants.push(variant);
        all.push(format!("Self::{variant}"));
        let blur = blur
            .parse::<bool>()
            .expect("wallpaper_blur must be true or false");
        writeln!(
            arms,
            "Self::{variant} => Registration {{
                id: {id:?}, label: {label:?},
                capabilities: Capabilities {{ wallpaper_blur: {blur} }},
            }},"
        )
        .unwrap();
    }
    let code = format!(
        "#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Design {{ {} }}
        impl Design {{
            pub const ALL: [Self; {}] = [{}];
            fn registration(self) -> Registration {{
                match self {{ {arms} }}
            }}
        }}",
        variants.join(", "),
        all.len(),
        all.join(", "),
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("designs.rs"), code).unwrap();
}
