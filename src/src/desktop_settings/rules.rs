//! Only explicit user choices live here. Never infer launch data from a
//! provider caption, inspect a file or expand a selected object's path.
use crate::{
    organization::{View, folder_key, locate, place},
    *,
};
use std::collections::BTreeMap;

pub(super) const MAX_USERS: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuIcon {
    Star,
    Folder,
    Tool,
}
impl MenuIcon {
    pub const ALL: [Self; 3] = [Self::Star, Self::Folder, Self::Tool];
    pub fn label(self) -> &'static str {
        match self {
            Self::Star => "星标",
            Self::Folder => "文件夹",
            Self::Tool => "工具",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserAction {
    Separator,
    Application(String),
    Folder(String),
    /// Absolute executable and its literal Windows argument tail.
    Command {
        target: String,
        args: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Rule {
    pub name: Option<String>,
    pub icon: Option<MenuIcon>,
    pub action: Option<UserAction>,
}
pub(super) type Rules = BTreeMap<MenuScope, BTreeMap<String, Rule>>;

fn bounded(text: &str, max: usize) -> bool {
    !text.chars().any(char::is_control) && text.encode_utf16().count() <= max
}

pub(super) fn user_key(key: &str) -> bool {
    key.len() == 5 && key.starts_with('u') && key[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

impl Rule {
    pub fn validate(&self, key: &str) -> AppResult<()> {
        if let Some(name) = &self.name
            && (name.is_empty() || name != name.trim() || !bounded(name, 48))
        {
            return Err("请输入 1 到 48 个字符的名称，不含换行或制表符".into());
        }
        let Some(action) = &self.action else {
            return if codec::valid(key) || (folder_key(key) && self.name.is_none()) {
                Ok(())
            } else {
                Err("菜单项标识无效".into())
            };
        };
        if !user_key(key) {
            return Err("用户项标识无效".into());
        }
        let target = match action {
            UserAction::Separator => {
                return if self.name.is_none() && self.icon.is_none() {
                    Ok(())
                } else {
                    Err("分隔线不支持名称或图标".into())
                };
            }
            UserAction::Application(path) | UserAction::Folder(path) => path,
            UserAction::Command { target, args } => {
                if !bounded(args, 8192) {
                    return Err("参数最多 8192 个字符，不含换行或制表符".into());
                }
                target
            }
        };
        if self.name.is_none() {
            return Err("请输入名称".into());
        }
        // Drive-qualified paths only, including on non-Windows test hosts.
        if !bounded(target, 4096)
            || !matches!(target.as_bytes(),[drive,b':',b'\\'|b'/',..] if drive.is_ascii_alphabetic())
            || target[3..].contains([':', '"', '<', '>', '|', '?', '*'])
            || target.trim() != target
        {
            return Err("请填写完整的本地路径，不含引号".into());
        }
        if !matches!(action, UserAction::Folder(_))
            && !target
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("exe"))
        {
            return Err("请指定 .exe 应用程序".into());
        }
        Ok(())
    }
}

impl Preferences {
    fn rule(&self, scope: MenuScope, key: &str) -> Option<&Rule> {
        self.organization.rules.get(&scope)?.get(key)
    }
    pub fn user_action(&self, scope: MenuScope, key: &str) -> Option<&UserAction> {
        self.rule(scope, key)?.action.as_ref()
    }
    pub fn menu_name(&self, scope: MenuScope, key: &str) -> Option<&str> {
        self.rule(scope, key)?.name.as_deref()
    }
    pub fn menu_icon(&self, scope: MenuScope, key: &str) -> Option<MenuIcon> {
        self.rule(scope, key)?.icon
    }
    pub fn has_menu_rules(&self, scope: MenuScope) -> bool {
        self.has_tree(scope)
            || self.organization.rules.contains_key(&scope)
            || self.hidden.iter().any(|(s, _)| *s == scope)
    }
    pub fn reset_scope(&mut self, scope: MenuScope) {
        self.organization.trees.remove(&scope);
        self.organization.rules.remove(&scope);
        self.hidden.retain(|(s, _)| *s != scope);
    }
    pub(super) fn remove_rule(&mut self, scope: MenuScope, key: &str) {
        if let Some(rules) = self.organization.rules.get_mut(&scope) {
            rules.remove(key);
            if rules.is_empty() {
                self.organization.rules.remove(&scope);
            }
        }
    }
    pub fn set_menu_style(
        &mut self,
        scope: MenuScope,
        key: &str,
        name: Option<&str>,
        icon: Option<MenuIcon>,
    ) -> AppResult<()> {
        let rule = Rule {
            name: name.map(|n| n.trim().into()),
            icon,
            action: self.user_action(scope, key).cloned(),
        };
        rule.validate(key)?;
        if folder_key(key)
            && !self
                .organization
                .trees
                .get_mut(&scope)
                .is_some_and(|nodes| locate(nodes, key).is_some())
        {
            return Err("找不到分组".into());
        }
        if rule == Rule::default() {
            self.remove_rule(scope, key)
        } else {
            self.organization
                .rules
                .entry(scope)
                .or_default()
                .insert(key.into(), rule);
        }
        Ok(())
    }
    pub fn add_user(
        &mut self,
        scope: MenuScope,
        roots: &[String],
        parent: Option<&str>,
        name: &str,
        action: UserAction,
    ) -> AppResult<String> {
        let key = (1..=MAX_USERS)
            .map(|i| format!("u{i:04x}"))
            .find(|k| self.rule(scope, k).is_none())
            .ok_or("此菜单的用户项已达上限")?;
        let rule = Rule {
            name: (action != UserAction::Separator).then(|| name.trim().into()),
            icon: None,
            action: Some(action),
        };
        rule.validate(&key)?;
        let mut nodes = self.project(scope, roots, View::Edit);
        place(&mut nodes, MenuNode::Item(key.clone()), parent, None)?;
        self.organization.trees.insert(scope, nodes);
        self.organization
            .rules
            .entry(scope)
            .or_default()
            .insert(key.clone(), rule);
        Ok(key)
    }
    pub fn edit_user(
        &mut self,
        scope: MenuScope,
        key: &str,
        name: &str,
        action: UserAction,
    ) -> AppResult<()> {
        let previous = self.user_action(scope, key).ok_or("找不到用户项")?;
        if *previous == UserAction::Separator || action == UserAction::Separator {
            return Err("分隔线不能编辑".into());
        }

        let rule = Rule {
            name: Some(name.trim().into()),
            icon: self.menu_icon(scope, key),
            action: Some(action),
        };
        rule.validate(key)?;
        self.organization
            .rules
            .entry(scope)
            .or_default()
            .insert(key.into(), rule);
        Ok(())
    }
    pub fn delete_user(&mut self, scope: MenuScope, key: &str) -> AppResult<()> {
        self.user_action(scope, key).ok_or("只能删除用户项")?;
        let nodes = self
            .organization
            .trees
            .get_mut(&scope)
            .ok_or("找不到用户项")?;
        let (siblings, i) = locate(nodes, key).ok_or("找不到用户项")?;
        siblings.remove(i);
        if nodes.is_empty() {
            self.organization.trees.remove(&scope);
        }
        self.remove_rule(scope, key);
        self.hidden.remove(&(scope, key.into()));
        Ok(())
    }
}
