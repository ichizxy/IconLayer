//! A single tree for the native and drawn menus. User labels are display
//! text only, never shortcuts, command keys, or lookup paths.
use super::{AppResult, Command, History, Layout, Scope, Workspace, manager, presenter::Row};
use crate::shelf::{
    Panel,
    edit::{ARRANGEMENTS, Choice},
};
use std::collections::HashSet;
use unicode_segmentation::UnicodeSegmentation;

const RELEASE: &str = "移回桌面";
const EMPTY: (&str, &str) = ("新建收纳盒", "新建 Dock");
const FILL: (&str, &str) = ("新建收纳盒并放入", "新建 Dock 并放入");
const HISTORY: (&str, &str) = ("撤销收纳", "重做收纳");

pub(super) struct Menu {
    pub rows: Vec<Row>,
    commands: Vec<Command>,
}

struct Builder {
    commands: Vec<Command>,
    room_for_panel: bool,
    room_for_tab: bool,
}

impl Menu {
    pub fn build(workspace: &Workspace, scope: Scope, history: History) -> AppResult<Self> {
        let panels = &workspace.panels;
        let mut builder = Builder {
            commands: Vec::new(),
            room_for_panel: workspace.has_room(1, 0),
            room_for_tab: workspace.has_room(0, 1),
        };
        let rows = match scope {
            Scope::Panel(id) => {
                let mut rows = builder.panel(workspace.panel(id).ok_or("找不到收纳盒")?, false);
                if history.undo || history.redo {
                    rows.push(Row::default());
                    rows.push(builder.item(HISTORY.0, "\u{e7a7}", Command::Undo, history.undo));
                    rows.push(builder.item(HISTORY.1, "\u{e7a6}", Command::Redo, history.redo));
                }
                rows
            }
            Scope::Manage | Scope::Collect { .. } => builder.overview(panels, scope, history),
        };
        Ok(Self {
            rows,
            commands: builder.commands,
        })
    }

    pub fn resolve(&self, index: usize) -> AppResult<Command> {
        self.commands
            .get(index)
            .copied()
            .filter(|_| manager::enabled(&self.rows, index))
            .ok_or_else(|| "收纳命令已不可用".into())
    }
}

impl Builder {
    fn item(&mut self, label: &str, icon: &str, command: Command, enabled: bool) -> Row {
        let index = self.commands.len();
        self.commands.push(command);
        Row {
            label: label.into(),
            icon: icon.into(),
            command: Some(index),
            enabled,
            ..Default::default()
        }
    }

    fn overview(&mut self, panels: &[Panel], scope: Scope, history: History) -> Vec<Row> {
        use Command::*;
        let manage = scope == Scope::Manage;
        let mut ordered: Vec<_> = panels.iter().collect();
        // Raising a panel must not renumber identical names in the next menu.
        ordered.sort_by_key(|p| p.id);
        let mut rows = if !manage && let [only] = ordered.as_slice() {
            self.tabs(only, true)
        } else {
            let names = ordered.iter().map(|p| p.active_tab().name.as_str());
            named_rows(names, |i, label| {
                let panel = ordered[i];
                if manage {
                    branch(label, self.panel(panel, true))
                } else if panel.tabs.len() == 1 {
                    self.item(
                        label,
                        "",
                        Collect(panel.active),
                        panel.active_tab().browse.root.is_none(),
                    )
                } else {
                    branch(label, self.tabs(panel, true))
                }
            })
        };
        if let Scope::Collect {
            allow_release: true,
        } = scope
        {
            rows.push(self.item(RELEASE, "\u{e7f4}", Release, true));
        }
        if !rows.is_empty() {
            rows.push(Row::default());
        }
        let room = self.room_for_panel && self.room_for_tab;
        let (grid, dock) = if manage { EMPTY } else { FILL };
        rows.push(self.item(grid, "\u{e710}", Create(Layout::Grid), room));
        rows.push(self.item(dock, "\u{e710}", Create(Layout::Dock), room));
        if manage && (history.undo || history.redo) {
            rows.push(Row::default());
            rows.push(self.item(HISTORY.0, "\u{e7a7}", Undo, history.undo));
            rows.push(self.item(HISTORY.1, "\u{e7a6}", Redo, history.redo));
        }
        rows
    }

    fn panel(&mut self, panel: &Panel, manage: bool) -> Vec<Row> {
        use Command::*;
        let id = panel.id;
        let active = panel.active;
        let locked = panel.locked;
        let dock = panel.style.layout == Layout::Dock;
        let mut rows = Vec::new();
        if manage {
            let title = if panel.collapsed {
                "展开并置顶"
            } else {
                "移到最前"
            };
            rows.push(self.item(title, "", Activate(active), true));
        }
        rows.push(self.item("容器设置…", "\u{e713}", Edit(id), true));
        rows.push(self.item("新建标签页", "\u{e710}", NewTab(id), self.room_for_tab));
        if panel.tabs.len() > 1 {
            rows.push(branch("切换标签页", self.tabs(panel, false)));
            rows.push(self.item(
                "拆出当前页",
                "",
                Detach(active),
                !locked && self.room_for_panel,
            ));
            rows.push(self.item("移除当前页", "", RemoveTab(active), true));
        }
        rows.push(Row::default());
        // Keep file views together without renumbering editor controls.
        let mut views = ARRANGEMENTS.to_vec();
        views.sort_by_key(|(choice, _)| matches!(choice, Choice::Dock { .. }));
        let layouts = views
            .into_iter()
            .map(|(choice, name)| {
                let name = match choice {
                    Choice::Layout(Layout::List) => "单列列表",
                    Choice::Layout(Layout::Columns) => "多列列表",
                    Choice::Layout(Layout::Details) => "详细信息",
                    _ => name,
                };
                let checked = choice.checked(panel);
                let enabled = !checked && choice.enabled(panel);
                let command = match choice {
                    Choice::Layout(layout) => Convert(id, layout),
                    Choice::Dock { vertical } => Dock { id, vertical },
                    _ => unreachable!("not an arrangement"),
                };
                Row {
                    checked,
                    ..self.item(name, "", command, enabled)
                }
            })
            .collect();
        let opts = &panel.active_tab().browse;
        let mut mapping = vec![self.item(
            if opts.root.is_some() {
                "更换映射文件夹…"
            } else {
                "映射文件夹…"
            },
            "",
            Map(active),
            true,
        )];
        if opts.root.is_some() {
            mapping.push(self.item("解除映射", "", Unmap(active), true));
        }
        mapping.push(Row::default());
        for (name, command, checked) in [
            ("在盒内打开文件夹", External(active), !opts.external),
            ("允许浏览上级目录", Confine(active), !opts.confined),
            ("允许修改文件", ReadOnly(active), !opts.read_only),
        ] {
            mapping.push(Row {
                checked,
                ..self.item(name, "", command, true)
            });
        }
        rows.push(branch("当前页文件夹", mapping));
        rows.push(branch("布局", layouts));
        rows.push(self.sorting(panel.active_tab()));
        if panel.style.layout == Layout::Details {
            let columns = panel.style.columns;
            let choices = crate::shelf::DETAIL_FIELDS
                .into_iter()
                .map(|(field, label)| Row {
                    checked: columns.shows(field),
                    ..self.item(
                        label,
                        "",
                        ToggleColumn(id, field),
                        columns.toggled(field).is_some(),
                    )
                })
                .collect();
            rows.push(branch("显示列", choices));
            rows.push(Row {
                checked: !panel.style.hide_heading,
                ..self.item("显示表头", "", Heading(id, panel.style.hide_heading), true)
            });
        }
        rows.push(self.item("自动收纳…", "", Organize(active), opts.root.is_none()));
        let (title, glyph) = if locked {
            ("解锁位置", "\u{e785}")
        } else {
            ("锁定位置", "\u{e72e}")
        };
        rows.push(self.item(title, glyph, Lock(id, !locked), true));
        if !manage || !panel.collapsed {
            let title = if panel.collapsed { "展开" } else { "收起" };
            rows.push(self.item(title, "", Collapse(id, !panel.collapsed), true));
        }
        rows.push(Row::default());
        let title = if dock {
            "解散 Dock"
        } else {
            "解散收纳盒"
        };
        rows.push(self.item(title, "", Dissolve(id), true));
        rows
    }

    fn sorting(&mut self, tab: &crate::shelf::Tab) -> Row {
        use icon_kernel::command::Sort::*;
        let mut radio = |name, order| {
            let checked = tab.sort == order;
            Row {
                checked,
                ..self.item(name, "", Command::SortPage(tab.id, order), !checked)
            }
        };
        let mut rows = vec![
            radio(
                if tab.browse.root.is_some() {
                    "默认排序"
                } else {
                    "手动排序"
                },
                None,
            ),
            Row::default(),
        ];
        let mut direction = None;
        for (name, asc, desc, default) in [
            ("名称", Name, NameDescending, Name),
            ("类型", Type, TypeDescending, Type),
            ("大小", Size, SizeDescending, Size),
            ("修改日期", ModifiedAscending, Modified, Modified),
            ("扩展名", Extension, ExtensionDescending, Extension),
        ] {
            let current = tab.sort.filter(|&s| s == asc || s == desc);
            if current.is_some() {
                direction = Some((asc, desc));
            }
            rows.push(radio(name, Some(current.unwrap_or(default))));
        }
        if let Some((asc, desc)) = direction {
            rows.extend([
                Row::default(),
                radio("升序", Some(asc)),
                radio("降序", Some(desc)),
            ]);
        }
        branch("排序方式", rows)
    }

    fn tabs(&mut self, panel: &Panel, collect: bool) -> Vec<Row> {
        named_rows(panel.tabs.iter().map(|t| t.name.as_str()), |i, label| {
            let tab = panel.tabs[i].id;
            let command = if collect {
                Command::Collect(tab)
            } else {
                Command::Activate(tab)
            };
            let checked = !collect && tab == panel.active;
            Row {
                checked,
                ..self.item(
                    label,
                    "",
                    command,
                    !checked && (!collect || panel.tabs[i].browse.root.is_none()),
                )
            }
        })
    }
}

fn branch(label: &str, children: Vec<Row>) -> Row {
    Row {
        label: label.into(),
        children,
        enabled: true,
        ..Default::default()
    }
}

fn caption(name: &str) -> String {
    let plain: String = name
        .chars()
        .filter(|c| !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .map(|c| {
            if c.is_control() || c.is_whitespace() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let short = plain.trim();
    if short.is_empty() {
        return "未命名".into();
    }
    let mut graphemes = short.graphemes(true);
    let head = graphemes.by_ref().take(20).collect::<String>();
    let label = if graphemes.next().is_some() {
        head + "…"
    } else {
        head
    };
    label.replace('&', "&&")
}

/// One-level lists for ordinary workspaces. Even 1024 tabs need at most
/// 32 rows per level. Numbering precedes the name so ellipsis cannot hide it.
fn named_rows<'a>(
    names: impl Iterator<Item = &'a str>,
    mut make: impl FnMut(usize, &str) -> Row,
) -> Vec<Row> {
    const PAGE: usize = 32;
    let names: Vec<_> = names.map(caption).collect();
    let mut seen: HashSet<_> = [
        RELEASE, EMPTY.0, EMPTY.1, FILL.0, FILL.1, HISTORY.0, HISTORY.1,
    ]
    .into_iter()
    .map(str::to_lowercase)
    .collect();
    let numbered = names.len() > PAGE || names.iter().any(|name| !seen.insert(name.to_lowercase()));
    let mut rows = Vec::new();
    for (page, chunk) in names.chunks(PAGE).enumerate() {
        let start = page * PAGE;
        let mut group = Vec::new();
        for (offset, name) in chunk.iter().enumerate() {
            let i = start + offset;
            group.push(if numbered {
                make(i, &format!("{} · {name}", i + 1))
            } else {
                make(i, name)
            });
        }
        if names.len() <= PAGE {
            return group;
        }
        let label = format!("{}–{}　{}", start + 1, start + chunk.len(), chunk[0]);
        let checked = group.iter().any(|r| r.checked);
        rows.push(Row {
            checked,
            ..branch(&label, group)
        });
    }
    rows
}
