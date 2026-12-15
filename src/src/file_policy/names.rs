//! Leaf names only. The host splits paths and reserves each proposed name.
use crate::paste::{Action, Effect, Name};
use alloc::{
    format,
    string::{FromUtf16Error, String},
};

#[cfg(test)]
mod tests;

pub const MAX_UTF16: usize = 255;

pub struct Edit<'a> {
    pub visible: &'a str,
    pub hidden: &'a str,
    /// End of the initial selection in UTF-16 code units.
    pub selection: usize,
}

impl<'a> Edit<'a> {
    /// Supply the host's file stem, without interpreting the shell label
    /// as a path. A shortcut's label may even be the name of its target.
    pub fn new(leaf: &'a str, stem: &'a str, display: &str, directory: bool) -> Self {
        let stem = if directory { leaf } else { stem };
        let suffix = leaf.strip_prefix(stem).unwrap_or_default();
        let hide = display == stem || suffix.eq_ignore_ascii_case(".lnk");
        Self {
            visible: if hide { stem } else { leaf },
            hidden: if hide { suffix } else { "" },
            selection: stem.encode_utf16().count(),
        }
    }

    pub fn limit(&self) -> usize {
        MAX_UTF16.saturating_sub(self.hidden.encode_utf16().count())
    }

    pub fn finish(&self, input: &[u16]) -> Result<Option<String>, FromUtf16Error> {
        if input.is_empty() {
            return Ok(None);
        }
        let mut text = String::from_utf16(input)?;
        text.push_str(self.hidden);
        Ok(Some(text))
    }
}

/// Adding the first extension needs no warning; removing one does.
pub fn extension_changed(old: Option<&str>, new: Option<&str>) -> bool {
    old.is_some_and(|old| new.is_none_or(|new| old.to_lowercase() != new.to_lowercase()))
}

pub fn valid_name(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.encode_utf16().count() > MAX_UTF16
        || name
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
    {
        return false;
    }
    let base = name
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].into_iter().any(|s| {
        base.strip_prefix(s)
            .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
    })
}

fn numbered(label: &str, n: usize) -> String {
    if n == 1 {
        label.into()
    } else {
        format!("{label} ({n})")
    }
}

pub fn created(label: &str, extension: Option<&str>, n: usize) -> String {
    let mut leaf = format!("新建{}", numbered(label, n));
    if let Some(ext) = extension {
        leaf.push('.');
        leaf.push_str(ext);
    }
    leaf
}

/// The host can splice this into an OS string without converting the source.
#[derive(Debug, PartialEq, Eq)]
pub enum PasteSuffix {
    BeforeExtension(String),
    AfterLeaf(String),
}

/// The first attempt is 1. A conflict has already consumed the original.
pub fn paste_suffix(action: Action, directory: bool, n: usize) -> PasteSuffix {
    let link = action.effect == Effect::Link;
    let conflict = action.name == Name::Conflict;
    let label = if link {
        " - 快捷方式"
    } else if conflict {
        ""
    } else {
        " - 副本"
    };
    let mut suffix = numbered(label, n + usize::from(conflict));
    if link {
        suffix.push_str(".lnk");
    }
    if link || directory {
        PasteSuffix::AfterLeaf(suffix)
    } else {
        PasteSuffix::BeforeExtension(suffix)
    }
}
