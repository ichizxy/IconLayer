//! Bind session-owned rows to the shared popup layout without loading children.
use super::Row;
use crate::AppResult;
use std::rc::Rc;
use ui_core::{
    Rect,
    popup::{Anchor, Layout, LayoutError, Navigation, RowKind, Scale},
};

impl Row {
    pub(in crate::menu) fn submenu(&self) -> bool {
        self.lazy.is_some() || !self.children.is_empty()
    }

    pub(in crate::menu) fn separator(&self) -> bool {
        self.label.is_empty() && self.command.is_none() && !self.submenu()
    }

    pub(in crate::menu) fn enabled(&self) -> bool {
        self.enabled
            && (self.command.is_some() ^ self.submenu())
            && (self.lazy.is_none() || self.folder || self.children.is_empty())
    }

    pub(in crate::menu) fn parts(&self) -> (&str, &str) {
        self.label
            .split_once('\t')
            .unwrap_or((&self.label, self.accelerator))
    }

    // A root shortcut can enter only the single, enabled management group.
    // Do not load Shell submenus or infer bindings from caption text.
    pub(in crate::menu) fn forwarded(rows: &[Self], shortcut: &str) -> Option<(usize, usize)> {
        if !crate::menu::shortcuts::forwards(shortcut) {
            return None;
        }
        let mut groups = rows.iter().enumerate().filter(|(_, row)| {
            row.forward_accelerators && row.enabled() && !row.children.is_empty()
        });
        let (parent, group) = groups.next()?;
        if groups.next().is_some() {
            return None;
        }
        Some((parent, accelerator(&group.children, shortcut)?))
    }

    // Windows uses && for a literal ampersand. Captions are never command IDs.
    pub(super) fn caption(&self) -> (String, Option<char>) {
        let mut chars = self.parts().0.chars();
        let mut name = String::new();
        let mut mnemonic = None;
        while let Some(ch) = chars.next() {
            if ch == '&' {
                if let Some(next) = chars.next() {
                    if next != '&' {
                        mnemonic.get_or_insert(next.to_ascii_uppercase());
                    }
                    name.push(next);
                }
            } else {
                name.push(ch);
            }
        }
        (name, mnemonic)
    }
}

pub(super) fn accelerator(rows: &[Row], binding: &str) -> Option<usize> {
    let mut matches = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| !binding.is_empty() && row.enabled() && row.accelerator == binding);
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

// A moved command still owns its shortcut. Only descend into static user
// folders; never load a Shell branch or accept an ambiguous binding.
pub(super) fn folder_command(rows: &[Row], binding: &str) -> Option<usize> {
    fn visit(rows: &[Row], binding: &str, found: &mut Option<usize>) -> Option<()> {
        for row in rows.iter().filter(|row| row.enabled()) {
            if row.folder {
                visit(&row.children, binding, found)?;
            } else if row.accelerator == binding && found.replace(row.command?).is_some() {
                return None;
            }
        }
        Some(())
    }
    let mut found = None;
    visit(rows, binding, &mut found)?;
    found
}

pub(super) struct Panel {
    pub rows: Rc<[Row]>,
    pub layout: Layout,
}

impl Panel {
    pub fn new(
        rows: impl Into<Rc<[Row]>>,
        scale: Scale,
        work: Rect,
        anchor: Anchor,
        desired: i32,
    ) -> AppResult<Self> {
        let rows = rows.into();
        let kinds = rows.iter().map(|row| {
            if row.separator() {
                RowKind::Separator
            } else {
                RowKind::Item
            }
        });
        let layout =
            Layout::new(kinds, scale, work, anchor, desired).map_err(|error| match error {
                LayoutError::NoSpace => "工作区不足或没有菜单项",
                LayoutError::TooLong => "菜单过长",
            })?;
        Ok(Self { rows, layout })
    }

    pub fn navigate(&self, key: Navigation) -> Option<usize> {
        self.layout.navigate(key, |i| self.rows[i].enabled())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lazy_parent_has_one_source_and_cannot_be_a_command() {
        let mut row = Row {
            label: "发送到(&N)".into(),
            lazy: Some(0),
            enabled: true,
            ..Row::default()
        };
        assert!(row.submenu() && row.enabled() && !row.separator());
        row.command = Some(1);
        assert!(!row.enabled());
        row.command = None;
        row.children.push(Row::default());
        assert!(!row.enabled());
    }

    #[test]
    fn navigation_observes_a_lazy_parent_disabled_after_opening() -> AppResult<()> {
        let rows = vec![
            Row {
                label: "发送到".into(),
                lazy: Some(0),
                enabled: true,
                ..Row::default()
            },
            Row::default(),
            Row {
                label: "复制".into(),
                command: Some(1),
                enabled: true,
                ..Row::default()
            },
        ];
        let mut panel = Panel::new(
            rows,
            Scale { dpi: 96 },
            Rect {
                right: 640,
                bottom: 480,
                ..Rect::default()
            },
            Anchor::Root(Default::default()),
            240,
        )?;
        assert_eq!(panel.navigate(Navigation::Home), Some(0));
        let before = panel.layout.bounds(2);
        let row = &mut Rc::make_mut(&mut panel.rows)[0];
        row.lazy = None;
        row.enabled = false;
        assert_eq!(panel.navigate(Navigation::Home), Some(2));
        assert_eq!(panel.layout.bounds(2), before);
        Ok(())
    }

    #[test]
    fn shortcut_and_literal_ampersand_are_not_mnemonics() {
        let mut row = Row {
            label: "A && B(&z)\tCtrl+Z".into(),
            ..Row::default()
        };
        assert_eq!(row.caption(), ("A & B(z)".into(), Some('Z')));
        row.label = "A && B\tCtrl+Z".into();
        assert_eq!(row.caption(), ("A & B".into(), None));
    }

    #[test]
    fn shortcuts_cross_only_enabled_user_folders_and_must_be_unique() {
        let copy = Row {
            label: "复制".into(),
            enabled: true,
            command: Some(5),
            accelerator: "Ctrl+C",
            ..Row::default()
        };
        let folder = |child| Row {
            label: "常用".into(),
            enabled: true,
            folder: true,
            children: vec![child],
            ..Row::default()
        };
        let mut nested = folder(folder(copy.clone()));
        let binding = |row: &Row| folder_command(std::slice::from_ref(row), "Ctrl+C");
        assert_eq!(binding(&nested), Some(5));
        assert_eq!(folder_command(&[nested.clone(), copy], "Ctrl+C"), None);
        nested.children[0].enabled = false;
        assert_eq!(binding(&nested), None);
        nested.children[0].enabled = true;
        nested.children[0].folder = false;
        assert_eq!(binding(&nested), None);
    }

    #[test]
    fn a_shell_caption_is_not_an_accelerator_binding() {
        let fake = Row {
            label: "删除(&D)\tCtrl+C".into(),
            enabled: true,
            command: Some(27),
            ..Row::default()
        };
        let copy = Row {
            label: "复制".into(),
            enabled: true,
            command: Some(42),
            accelerator: "Ctrl+C",
            ..Row::default()
        };
        assert_eq!(copy.parts(), ("复制", "Ctrl+C"));
        assert_eq!(accelerator(std::slice::from_ref(&fake), "Ctrl+C"), None);
        assert_eq!(accelerator(&[fake, copy.clone()], "Ctrl+C"), Some(1));
        assert_eq!(accelerator(&[copy.clone(), copy.clone()], "Ctrl+C"), None);
        assert_eq!(
            accelerator(
                &[Row {
                    enabled: false,
                    ..copy
                }],
                "Ctrl+C"
            ),
            None
        );
    }
}
