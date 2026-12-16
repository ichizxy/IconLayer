//! The rows produced by QueryContextMenu, before adding desktop management.
//! Visible text is a comparison cue. Only a unique, in-range leaf can have
//! a separately reported canonical verb; neither value authorizes a command.
use crate::{AppResult, menu::probe};
use std::collections::BTreeMap;
use windows::{
    Win32::UI::{Shell::IContextMenu, WindowsAndMessaging::*},
    core::PWSTR,
};

const CUES: [&str; 6] = ["view", "arrange", "sort", "group", "refresh", "new"];

#[derive(Default)]
pub(super) struct Query {
    labels: [usize; CUES.len()],
    rows: usize,
    separators: usize,
    verbs: Vec<&'static str>,
}

struct Entry {
    label: &'static str,
    disabled: bool,
    checked: bool,
    child: Option<i32>,
    id: Option<u32>,
}

fn entry(menu: HMENU, index: u32, token: fn(&str) -> &'static str) -> AppResult<Entry> {
    let mut buf = [0u16; 128];
    let mut info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_FTYPE | MIIM_ID | MIIM_STRING | MIIM_SUBMENU | MIIM_STATE,
        dwTypeData: PWSTR(buf.as_mut_ptr()),
        cch: buf.len() as u32,
        ..Default::default()
    };
    unsafe { GetMenuItemInfoW(menu, index, true, &mut info) }
        .map_err(|_| "不能核对 Shell 返回的原始条目")?;
    let child = if info.hSubMenu.is_invalid() {
        None
    } else {
        let count = unsafe { GetMenuItemCount(Some(info.hSubMenu)) };
        verify!(count >= 0);
        Some(count)
    };
    let separator = info.fType.contains(MFT_SEPARATOR);
    let label = if separator {
        "separator"
    } else if info.cch as usize >= buf.len() - 1 {
        "other"
    } else {
        token(&String::from_utf16_lossy(&buf[..info.cch as usize]))
    };
    Ok(Entry {
        label,
        disabled: info.fState.0 & (MFS_GRAYED | MFS_DISABLED).0 != 0,
        checked: info.fState.contains(MFS_CHECKED),
        child,
        id: (!separator && child.is_none()).then_some(info.wID),
    })
}

// Only report fixed tokens. Do not copy custom column names, extension
// labels, paths or keyboard annotations into the transcript.
fn child_label(text: &str) -> &'static str {
    let clean = text.replace('&', "");
    let mut name = clean.trim();
    if let Some((head, key)) = name.rsplit_once('(')
        && let Some(key) = key.strip_suffix(')')
        && key.len() == 1
        && key.as_bytes()[0].is_ascii_alphabetic()
    {
        name = head.trim_end();
    }
    match name {
        "" => "blank",
        "超大图标" | "Extra large icons" => "extra_large",
        "大图标" | "Large icons" => "large",
        "中等图标" | "Medium icons" => "medium",
        "小图标" | "Small icons" => "small",
        "列表" | "List" => "list",
        "详细信息" | "Details" => "details",
        "平铺" | "Tiles" => "tiles",
        "内容" | "Content" => "content",
        "名称" | "Name" => "name",
        "类型" | "Type" => "type",
        "大小" | "Size" => "size",
        "修改日期" | "Date modified" => "modified",
        "递增" | "Ascending" => "ascending",
        "递减" | "Descending" => "descending",
        "更多..." | "更多…" | "More..." | "More…" => "more",
        _ => probe::label(text),
    }
}

/// Snapshot only the immediate children already on the menu. A single
/// placeholder may later become a whole menu; do not initialize or open it.
pub(super) fn children(case: &str, menu: HMENU) -> AppResult<()> {
    let count = unsafe { GetMenuItemCount(Some(menu)) };
    verify!((1..=4096).contains(&count));
    let mut remaining = 4096;
    for pos in 0..count {
        let row = entry(menu, pos as u32, probe::label)?;
        let Some(len) = row.child else { continue };
        if !CUES.contains(&row.label) {
            continue;
        }
        let sub = unsafe { GetSubMenu(menu, pos) };
        verify!(!sub.is_invalid() && sub != menu && len <= remaining);
        verify!(unsafe { GetMenuItemCount(Some(sub)) } == len);
        remaining -= len;
        let mut tokens = Vec::new();
        for j in 0..len as u32 {
            let item = entry(sub, j, child_label)?;
            tokens.push(format!(
                "{}{}{}{}",
                item.label,
                if item.child.is_some() { ">" } else { "" },
                if item.disabled && item.label != "separator" {
                    "!"
                } else {
                    ""
                },
                if item.checked { "*" } else { "" },
            ));
        }
        println!(
            r#"{{"case":"{case}","level":"preinit_child","row":{pos},"label":"{}","items":{tokens:?},"expanded":false}}"#,
            row.label,
        );
    }
    Ok(())
}

fn offset(id: u32, span: u32, frequencies: &BTreeMap<u32, usize>) -> Option<u32> {
    // The shared native route passes idCmdFirst = 1. This is a range,
    // not a promise that the handler allocated every possible command.
    id.checked_sub(1)
        .filter(|&n| n < span && frequencies.get(&id) == Some(&1))
}

impl Query {
    pub fn read(case: &str, menu: HMENU, span: u32, context: &IContextMenu) -> AppResult<Self> {
        let count = unsafe { GetMenuItemCount(Some(menu)) };
        verify!((1..=4096).contains(&count));
        let rows = (0..count as u32)
            .map(|i| entry(menu, i, probe::label))
            .collect::<AppResult<Vec<_>>>()?;
        let mut frequencies = BTreeMap::new();
        for id in rows.iter().filter_map(|r| r.id) {
            *frequencies.entry(id).or_default() += 1;
        }
        let mut query = Self::default();
        let mut verbs = Vec::new();
        let mut children = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            if row.label == "separator" {
                query.separators += 1;
                continue;
            }
            query.rows += 1;
            if let Some(index) = CUES.iter().position(|&key| key == row.label) {
                query.labels[index] += 1;
            }
            if let Some(n) = row.child {
                children.push(format!(
                    r#"{{"row":{i},"label":"{}","preinit_rows":{n}}}"#,
                    row.label
                ));
            } else if let Some(verb) = row
                .id
                .and_then(|id| offset(id, span, &frequencies))
                .and_then(|n| probe::canonical(context, n))
            {
                query.verbs.push(verb);
                verbs.push(format!(
                    r#"{{"row":{i},"verb":"{verb}","enabled":{}}}"#,
                    !row.disabled
                ));
            }
        }
        verify!(query.rows > 0);
        let unknown = query.rows - children.len() - verbs.len();
        println!(
            r#"{{"case":"{case}","level":"query","rows":{},"separators":{},"submenus":[{}],"canonical_leaves":[{}],"unidentified_leaves":{unknown}}}"#,
            query.rows,
            query.separators,
            children.join(","),
            verbs.join(",")
        );
        Ok(query)
    }

    pub fn compare(&self, other: &Self, left: &str, right: &str) {
        let counts = CUES
            .iter()
            .enumerate()
            .map(|(i, key)| format!(r#""{key}":[{},{}]"#, self.labels[i], other.labels[i]))
            .collect::<Vec<_>>()
            .join(",");
        println!(
            r#"{{"compare_query":["{left}","{right}"],"non_separator_rows":[{},{}],"separators":[{},{}],"label_counts":{{{counts}}},"known_leaf_verbs":[{:?},{:?}]}}"#,
            self.rows, other.rows, self.separators, other.separators, self.verbs, other.verbs
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unique_leaf_offsets_inside_the_returned_span() {
        let ids = BTreeMap::from([(0, 1), (1, 1), (2, 2), (4, 1), (5, 1), (u32::MAX, 1)]);
        assert_eq!(offset(1, 4, &ids), Some(0));
        assert_eq!(offset(4, 4, &ids), Some(3));
        for id in [0, 2, 3, 5, u32::MAX] {
            assert_eq!(offset(id, 4, &ids), None);
        }
    }

    #[test]
    fn child_labels_are_not_arbitrary_menu_text() {
        assert_eq!(child_label("列表(&L)"), "list");
        assert_eq!(child_label("&Date modified"), "modified");
        assert_eq!(child_label(""), "blank");
        assert_eq!(child_label("名称\tD:/secret"), "other");
        assert_eq!(child_label("User-defined column"), "other");
    }
}
