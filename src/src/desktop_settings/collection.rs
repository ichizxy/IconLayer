//! Ordered opt-in rules. A page token is a reference, never a file capability.
use super::AppResult;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub panel: u64,
    pub tab: u64,
    pub binding: u128,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub automatic: bool,
    pub rows: Vec<Rule>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Any,
    File,
    Folder,
    Shortcut,
    Image,
    Document,
    Media,
    Archive,
}

impl Kind {
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::Any, "所有项目"),
        (Self::File, "文件"),
        (Self::Folder, "文件夹"),
        (Self::Shortcut, "快捷方式"),
        (Self::Image, "图片"),
        (Self::Document, "文档"),
        (Self::Media, "音频和视频"),
        (Self::Archive, "压缩包"),
    ];
    fn matches(self, ext: Option<&str>) -> bool {
        let one = |types: &str| ext.is_some_and(|e| types.split_whitespace().any(|v| v == e));
        match self {
            Self::Any => true,
            Self::File => ext.is_some(),
            Self::Folder => ext.is_none(),
            Self::Shortcut => one("lnk url appref-ms"),
            Self::Image => one("png jpg jpeg bmp tiff tif webp gif heic avif svg ico"),
            Self::Document => one("txt doc docx xls xlsx pdf ppt pptx md csv rtf odt ods"),
            Self::Media => one("mp3 wav flac m4a ogg mp4 avi mkv wmv mov webm aac"),
            Self::Archive => one("zip rar 7z gz tgz tar bz2 xz cab"),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub target: Target,
    pub enabled: bool,
    pub kind: Kind,
    pub extensions: String,
    pub keyword: String,
    pub exclude: String,
    pub min_kb: Option<u64>,
    pub days: Option<u32>,
}

fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split([',', '，', ';', '；'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

impl Rule {
    pub fn new(target: Target) -> Self {
        Self {
            target,
            enabled: true,
            kind: Kind::Image,
            extensions: String::new(),
            keyword: String::new(),
            exclude: String::new(),
            min_kb: None,
            days: None,
        }
    }
    pub fn title(&self) -> String {
        let mut name = Kind::ALL[self.kind as usize].1.to_owned();
        let ext = if self.kind == Kind::Folder {
            ""
        } else {
            &self.extensions
        };
        for text in [ext, &self.keyword] {
            if !text.is_empty() {
                name.push_str(" · ");
                name.push_str(text);
            }
        }
        name
    }
}
pub const MAX_RULES: usize = 64;
impl Rules {
    pub fn validate(&self) -> AppResult<()> {
        if self.rows.len() > MAX_RULES || self.automatic && self.rows.is_empty() {
            return Err("请设置 1 到 64 条收纳规则".into());
        }
        for r in &self.rows {
            if r.target.panel == 0
                || r.target.tab == 0
                || r.target.binding == 0
                || r.target.panel == r.target.tab
            {
                return Err("请选择目标标签页".into());
            }
            if [&r.keyword, &r.extensions, &r.exclude]
                .into_iter()
                .any(|v| v.encode_utf16().count() > 128 || v.contains(char::is_control))
            {
                return Err("条件不能超过 128 个字符或包含控制字符".into());
            }
            if !r.extensions.is_empty()
                && (words(&r.extensions).next().is_none()
                    || words(&r.extensions).any(|v| {
                        let ext = v.strip_prefix('.').unwrap_or(v);
                        ext.is_empty()
                            || ext.contains(['.', '*', '?', '/', '\\'])
                            || ext.contains(char::is_whitespace)
                    }))
            {
                return Err("扩展名请用逗号分隔，例如 png, jpg".into());
            }
            if r.kind == Kind::Folder && (!r.extensions.is_empty() || r.min_kb.is_some()) {
                return Err("文件夹不能指定扩展名或大小".into());
            }
            if r.min_kb.is_some_and(|n| n > u64::MAX / 1024)
                || r.days.is_some_and(|n| !(1..=36500).contains(&n))
            {
                return Err("请检查大小和天数（1–36500）".into());
            }
        }
        Ok(())
    }

    /// Inputs use the listing's lowercase display name and real extension.
    /// None is a directory; Some("") is an extensionless file. Times are FILETIME ticks.
    pub fn first(
        &self,
        name: &str,
        ext: Option<&str>,
        size: Option<u64>,
        modified: Option<u64>,
        now: u64,
    ) -> Option<Target> {
        self.rows
            .iter()
            .find(|r| {
                r.enabled
                    && !words(&r.exclude).any(|v| name.contains(&v.to_lowercase()))
                    && r.kind.matches(ext)
                    && (r.extensions.is_empty()
                        || ext.is_some_and(|ext| {
                            words(&r.extensions)
                                .any(|v| ext == v.trim_start_matches('.').to_lowercase())
                        }))
                    && name.contains(&r.keyword.to_lowercase())
                    && r.min_kb.is_none_or(|n| size.is_some_and(|b| b / 1024 >= n))
                    && r.days.is_none_or(|days| {
                        modified.is_some_and(|t| {
                            t <= now && now - t <= u64::from(days) * 864_000_000_000
                        })
                    })
            })
            .map(|r| r.target)
    }

    pub(super) fn write(&self, out: &mut String) {
        if self.rows.is_empty() {
            return;
        }
        out.push_str(&format!("collect {}\n", self.automatic));
        for row in &self.rows {
            let Target {
                panel,
                tab,
                binding,
            } = row.target;
            out.push_str(&format!(
                "into {panel} {tab} {binding} {} {} {} {}\t{}\t{}\t{}\n",
                row.enabled,
                row.kind as u8,
                row.min_kb.map_or("-".into(), |n| n.to_string()),
                row.days.unwrap_or(0),
                row.extensions,
                row.keyword,
                row.exclude
            ));
        }
    }
    pub(super) fn read<'a>(
        lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    ) -> Option<Self> {
        let Some(header) = lines.next_if(|l| l.starts_with("collect ")) else {
            return Some(Self::default());
        };
        let automatic = header.strip_prefix("collect ")?.parse().ok()?;
        let mut rows = Vec::new();
        while let Some(line) = lines.next_if(|l| l.starts_with("into ")) {
            if rows.len() >= MAX_RULES {
                return None;
            }
            let mut fields = line[5..].split('\t');
            let mut values = fields.next()?.split(' ');
            let target = Target {
                panel: values.next()?.parse().ok()?,
                tab: values.next()?.parse().ok()?,
                binding: values.next()?.parse().ok()?,
            };
            let enabled = values.next()?.parse().ok()?;
            let kind = Kind::ALL.get(values.next()?.parse::<usize>().ok()?)?.0;
            let min_kb = match values.next()? {
                "-" => None,
                n => Some(n.parse().ok()?),
            };
            let days = match values.next()? {
                "0" => None,
                n => Some(n.parse().ok()?),
            };
            rows.push(Rule {
                target,
                enabled,
                kind,
                extensions: fields.next()?.into(),
                keyword: fields.next()?.into(),
                exclude: fields.next()?.into(),
                min_kb,
                days,
            });
            if fields.next().is_some() || values.next().is_some() {
                return None;
            }
        }
        (!rows.is_empty()).then_some(Self { automatic, rows })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Preferences, codec};
    #[test]
    fn ordered_rules_roundtrip_without_losing_exclusions_or_menu_rules() -> AppResult<()> {
        let target = Target {
            panel: 1,
            tab: 2,
            binding: 432,
        };
        let mut special = Rule::new(target);
        special.extensions = "PNG，.jpg".into();
        special.keyword = "截图".into();
        special.exclude = "临时, draft".into();
        let other = Target { tab: 3, ..target };
        let mut rules = Rules {
            automatic: true,
            rows: vec![special, Rule::new(other)],
        };
        let image = |r: &Rules, name| r.first(name, Some("png"), None, None, 0);
        assert_eq!(image(&rules, "截图1"), Some(target));
        assert_eq!(image(&rules, "截图draft"), Some(other));
        assert_eq!(image(&rules, "海岸"), Some(other));
        rules.rows.swap(0, 1);
        assert_eq!(image(&rules, "截图1"), Some(other));
        rules.rows[0].enabled = false;
        assert_eq!(image(&rules, "海岸"), None);
        let p = Preferences {
            collection: rules,
            ..Preferences::default()
        };
        let text = codec::encode(&p)?;
        assert_eq!(codec::decode(&text)?, p);
        assert!(codec::decode(&text.replace("into 1 2 432", "into 1 2 0")).is_err());
        assert!(codec::decode(&text.replace("into 1 2 432", "into 1 2 432 0")).is_err());
        Ok(())
    }

    #[test]
    fn directory_shortcut_metadata_and_missing_values() {
        let t = Target {
            panel: 1,
            tab: 2,
            binding: 432,
        };
        let mut r = Rules {
            automatic: false,
            rows: vec![Rule::new(t)],
        };
        r.rows[0].kind = Kind::Folder;
        assert_eq!(r.first("abc", None, None, None, 0), Some(t));
        assert_eq!(r.first("abc", Some(""), None, None, 0), None);
        r.rows[0].kind = Kind::Shortcut;
        r.rows[0].days = Some(1);
        r.rows[0].min_kb = Some(1);
        for (size, date, expected) in [
            (None, Some(1), None),
            (Some(1023), Some(1), None),
            (Some(1024), None, None),
            (Some(1024), Some(1), Some(t)),
            (Some(2048), Some(0), None),
        ] {
            assert_eq!(
                r.first("abc", Some("lnk"), size, date, 864_000_000_001),
                expected
            );
        }
    }
}
