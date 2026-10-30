//! Editable rule fields, without window handles or storage access.
use crate::domain::{
    catalog::ItemKind,
    organizer::{GroupId, Matcher, Rule},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchField {
    Extensions,
    NameContains,
    File,
    Folder,
    Shortcut,
    Shell,
}
pub const MATCH_FIELDS: [MatchField; 6] = [
    MatchField::Extensions,
    MatchField::NameContains,
    MatchField::File,
    MatchField::Folder,
    MatchField::Shortcut,
    MatchField::Shell,
];
impl MatchField {
    pub fn label(self) -> &'static str {
        match self {
            Self::Extensions => "扩展名",
            Self::NameContains => "文件名包含",
            Self::File => "普通文件",
            Self::Folder => "文件夹",
            Self::Shortcut => "快捷方式",
            Self::Shell => "系统项目",
        }
    }
    pub fn needs_text(self) -> bool {
        matches!(self, Self::Extensions | Self::NameContains)
    }
}
pub struct RuleFields {
    pub kind: MatchField,
    pub text: String,
    pub priority: String,
    pub target: GroupId,
}
impl From<&Rule> for RuleFields {
    fn from(rule: &Rule) -> Self {
        let (kind, text) = match &rule.matcher {
            Matcher::Extensions(values) => (MatchField::Extensions, values.join(", ")),
            Matcher::NameContains(text) => (MatchField::NameContains, text.clone()),
            Matcher::Kind(ItemKind::File) => (MatchField::File, String::new()),
            Matcher::Kind(ItemKind::Folder) => (MatchField::Folder, String::new()),
            Matcher::Kind(ItemKind::Shortcut) => (MatchField::Shortcut, String::new()),
            Matcher::Kind(ItemKind::Shell) => (MatchField::Shell, String::new()),
        };
        Self {
            kind,
            text,
            priority: rule.priority.to_string(),
            target: rule.target,
        }
    }
}
impl RuleFields {
    pub fn parse(&self, targets: &[GroupId]) -> Result<Rule, String> {
        if !targets.contains(&self.target) {
            return Err("请选择仍存在的分类盒子".into());
        }
        let priority = self
            .priority
            .trim()
            .parse::<i32>()
            .map_err(|_| "优先级应为 -2147483648 到 2147483647 之间的整数")?;
        let matcher = match self.kind {
            MatchField::Extensions => {
                let mut values = Vec::new();
                for value in self
                    .text
                    .split(|c: char| c.is_whitespace() || ",;，；".contains(c))
                    .filter(|s| !s.is_empty())
                {
                    let value = value.trim_start_matches('.').to_lowercase();
                    if value.is_empty() || value.chars().any(|c| ".<>:\"/\\|?*".contains(c)) {
                        return Err("扩展名不含通配符、路径或内部点号，例如 txt、pdf、gz".into());
                    }
                    if !values.contains(&value) {
                        values.push(value);
                    }
                }
                if values.is_empty() {
                    return Err("请至少输入一个扩展名".into());
                }
                Matcher::Extensions(values)
            }
            MatchField::NameContains => {
                let text = self.text.trim();
                if text.is_empty() {
                    return Err("请输入要匹配的文件名文字".into());
                }
                Matcher::NameContains(text.into())
            }
            MatchField::File => Matcher::Kind(ItemKind::File),
            MatchField::Folder => Matcher::Kind(ItemKind::Folder),
            MatchField::Shortcut => Matcher::Kind(ItemKind::Shortcut),
            MatchField::Shell => Matcher::Kind(ItemKind::Shell),
        };
        Ok(Rule {
            priority,
            target: self.target,
            matcher,
        })
    }
}

pub fn describe(rule: &Rule, target: &str) -> String {
    let fields = RuleFields::from(rule);
    let condition = if fields.text.is_empty() {
        fields.kind.label().to_owned()
    } else {
        format!("{}：{}", fields.kind.label(), fields.text)
    };
    format!("{}  |  {} → {}", rule.priority, condition, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        application::workspace::Workspace,
        domain::{
            catalog::{Availability, Item},
            organizer::Config,
        },
    };
    #[test]
    fn editor_rules_reclassify_while_preserving_manual_priority_and_atomic_failure() {
        let mut model = Workspace::new(Config::default(), Vec::new()).unwrap();
        let input = RuleFields {
            kind: MatchField::Extensions,
            text: ".TXT，pdf; TXT".into(),
            priority: "150".into(),
            target: 3,
        };
        let rule = input.parse(&[1, 2, 3]).unwrap();
        assert!(matches!(&rule.matcher, Matcher::Extensions(v) if v == &["txt", "pdf"]));
        let item = Item {
            target: std::env::temp_dir().join("rule-fixture-计划.TXT").into(),
            name: "计划.TXT".into(),
            kind: ItemKind::File,
            availability: Availability::Available,
            metadata: Default::default(),
        };
        model.replace_rules(vec![rule]).unwrap();
        assert_eq!(model.config().classify(&item), 3);
        model
            .assign_targets(std::slice::from_ref(&item.target), 2)
            .unwrap();
        assert_eq!(model.config().classify(&item), 2);
        let invalid = Rule {
            target: 9999,
            priority: 0,
            matcher: Matcher::Kind(ItemKind::File),
        };
        assert!(model.replace_rules(vec![invalid]).is_err());
        assert_eq!(model.config().rules[0].target, 3);
    }
    #[test]
    fn invalid_inputs_cannot_silently_create_useless_rules() {
        for (kind, text, priority, target) in [
            (MatchField::Extensions, "*.txt", "0", 1),
            (MatchField::Extensions, " ; ,", "0", 1),
            (MatchField::NameContains, "  ", "0", 1),
            (MatchField::File, "", "1.5", 1),
            (MatchField::File, "", "2147483648", 1),
            (MatchField::File, "", "0", 99),
        ] {
            assert!(
                RuleFields {
                    kind,
                    text: text.into(),
                    priority: priority.into(),
                    target
                }
                .parse(&[1])
                .is_err()
            );
        }
        let rule = RuleFields {
            kind: MatchField::NameContains,
            text: "计划".into(),
            priority: "-12".into(),
            target: 1,
        }
        .parse(&[1])
        .unwrap();
        assert!(matches!(rule.matcher, Matcher::NameContains(text) if text == "计划"));
    }
}
