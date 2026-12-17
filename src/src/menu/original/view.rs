//! Observe Explorer, never patch its checked state. A host toggle is
//! necessary only if the resulting value differs from the visible surface.
use super::*;
use crate::model::{IconSize, LayoutAction as L, Sort};
use windows::Win32::Storage::EnhancedStorage::*;

const COLUMNS: [(PROPERTYKEY, Sort, Sort); 4] = [
    (PKEY_ItemNameDisplay, Sort::Name, Sort::NameDescending),
    (PKEY_ItemTypeText, Sort::Type, Sort::TypeDescending),
    (PKEY_Size, Sort::Size, Sort::SizeDescending),
    (PKEY_DateModified, Sort::ModifiedAscending, Sort::Modified),
];

// Seed only our non-persistent, in-process desktop before asking Shell for
// a menu. In particular a second toggle must start from the visible value.
pub(super) fn configure(view: &IFolderView2, current: crate::model::View) -> AppResult<()> {
    let size = match current.size {
        IconSize::Small => 32,
        IconSize::Medium => 48,
        IconSize::Large => 96,
    };
    let mask = FWF_NOICONS.0 | FWF_AUTOARRANGE.0 | FWF_SNAPTOGRID.0;
    let flags = (i32::from(!current.visible) * FWF_NOICONS.0)
        | (i32::from(current.auto) * FWF_AUTOARRANGE.0)
        | (i32::from(current.grid) * FWF_SNAPTOGRID.0);
    unsafe {
        view.SetViewModeAndIconSize(FVM_ICON, size).map_err(error)?;
        view.SetCurrentFolderFlags(mask as u32, flags as u32)
            .map_err(error)?;
        if let Some(by) = current.sort {
            let (propkey, asc, _) = COLUMNS
                .into_iter()
                .find(|(_, asc, desc)| *asc == by || *desc == by)
                .ok_or("当前桌面不支持此排序列")?;
            view.SetSortColumns(&[SORTCOLUMN {
                propkey,
                direction: if by == asc {
                    SORT_ASCENDING
                } else {
                    SORT_DESCENDING
                },
            }])
            .map_err(error)?;
        }
    }
    Ok(())
}

pub(super) enum Change {
    Refresh,
    Sort(IFolderView2),
    View {
        view: IFolderView2,
        old: State,
        reselected_size: bool,
    },
    Unavailable,
}

impl Change {
    pub fn prepare(native: &Native, selected: &Selected) -> Option<Self> {
        let Some(branch) = selected.path.branch() else {
            return (selected.verb.as_deref() == Some("refresh")).then_some(Self::Refresh);
        };
        let branch = catalog::canonical(&native.context, native.offset(branch).ok()?)?;
        if !matches!(branch.as_str(), "arrange" | "view") {
            return None;
        }
        let Some(view) = native.desktop.as_ref().and_then(|d| d.folder().ok()) else {
            return Some(Self::Unavailable);
        };
        Some(if branch == "arrange" {
            Self::Sort(view)
        } else if let Ok(old) = State::read(&view) {
            Self::View {
                view,
                old,
                reselected_size: checked_radio(selected.path.parent, selected.path.id),
            }
        } else {
            Self::Unavailable
        })
    }

    pub fn action(self, arrangement: &Arrangement) -> AppResult<Option<Action>> {
        let change = match self {
            Self::Refresh => return Ok(Some(Action::Refresh)),
            Self::Sort(view) => Some(L::Sort(sort(&view)?)),
            Self::View {
                view,
                old,
                reselected_size,
            } => old.change(State::read(&view)?, arrangement, reselected_size),
            Self::Unavailable => return Err("系统查看方式已提交，无法读取桌面视图".into()),
        };
        Ok(change.map(Action::Layout))
    }
}

// Re-selecting the checked size in Explorer's View submenu is a no-op
// there, but the surface may have been zoomed independently since then.
fn checked_radio(parent: HMENU, id: u32) -> bool {
    let mut item = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_FTYPE | MIIM_STATE,
        ..Default::default()
    };
    unsafe { GetMenuItemInfoW(parent, id, false, &mut item) }.is_ok()
        && item.fType.contains(MFT_RADIOCHECK)
        && item.fState.contains(MFS_CHECKED)
}

fn sort(view: &IFolderView2) -> AppResult<Sort> {
    let count = unsafe { view.GetSortColumnCount() }.map_err(error)?;
    if !(1..=64).contains(&count) {
        return Err("系统排序列不可用".into());
    }
    let mut columns = vec![SORTCOLUMN::default(); count as usize];
    unsafe { view.GetSortColumns(&mut columns) }.map_err(error)?;
    sort_column(&columns[0])
}

fn sort_column(column: &SORTCOLUMN) -> AppResult<Sort> {
    let (_, ascending, descending) = COLUMNS
        .into_iter()
        .find(|(key, ..)| *key == column.propkey)
        .ok_or("当前桌面不支持此排序列")?;
    match column.direction {
        SORT_ASCENDING => Ok(ascending),
        SORT_DESCENDING => Ok(descending),
        _ => Err("系统排序方向不可用".into()),
    }
}

#[test]
fn shell_sort_direction_preserves_the_checked_column() -> AppResult<()> {
    use crate::model::{Desktop, View};
    for (propkey, tag, asc, desc) in [
        (
            PKEY_ItemNameDisplay,
            "name",
            Sort::Name,
            Sort::NameDescending,
        ),
        (PKEY_ItemTypeText, "type", Sort::Type, Sort::TypeDescending),
        (PKEY_Size, "size", Sort::Size, Sort::SizeDescending),
        (
            PKEY_DateModified,
            "modified",
            Sort::ModifiedAscending,
            Sort::Modified,
        ),
    ] {
        for (direction, expected) in [(SORT_ASCENDING, asc), (SORT_DESCENDING, desc)] {
            let by = sort_column(&SORTCOLUMN { propkey, direction })?;
            assert_eq!(by, expected);
            assert_eq!(Action::Layout(L::Sort(by)).tag(), tag);
            let view = View {
                sort: Some(by),
                ..View::default()
            };
            let menu = Arrangement::read(&Desktop::listed(vec![], view));
            let checked: Vec<_> = menu
                .entries
                .iter()
                .take(4)
                .filter(|row| row.checked)
                .map(|row| row.action.tag())
                .collect();
            assert_eq!(checked, [tag]);
        }
    }
    assert!(
        sort_column(&SORTCOLUMN {
            propkey: PKEY_Size,
            ..Default::default()
        })
        .is_err()
    );
    assert!(
        sort_column(&SORTCOLUMN {
            direction: SORT_ASCENDING,
            ..Default::default()
        })
        .is_err()
    );
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct State {
    flags: u32,
    size: i32,
}

impl State {
    fn read(view: &IFolderView2) -> AppResult<Self> {
        let mut mode = FOLDERVIEWMODE::default();
        let mut size = 0;
        unsafe {
            view.GetViewModeAndIconSize(&mut mode, &mut size)
                .map_err(error)?;
            let flags = view.GetCurrentFolderFlags().map_err(error)?;
            Ok(Self { flags, size })
        }
    }

    fn change(self, after: Self, arrangement: &Arrangement, reselected_size: bool) -> Option<L> {
        if self.size != after.size || reselected_size {
            let size = L::Size(match after.size {
                ..=39 => IconSize::Small,
                40..=71 => IconSize::Medium,
                _ => IconSize::Large,
            });
            return (!arrangement
                .entries
                .iter()
                .any(|item| item.action == Action::Layout(size) && item.checked))
            .then_some(size);
        }
        for (flag, action, inverted) in [
            (FWF_NOICONS, L::Visible, true),
            (FWF_AUTOARRANGE, L::Auto, false),
            (FWF_SNAPTOGRID, L::Grid, false),
        ] {
            let mask = flag.0 as u32;
            if (self.flags ^ after.flags) & mask != 0 {
                let desired = (after.flags & mask != 0) ^ inverted;
                return arrangement
                    .entries
                    .iter()
                    .find(|item| item.action == Action::Layout(action) && item.checked != desired)
                    .map(|_| action);
            }
        }
        None
    }
}

#[test]
fn mirror_only_actual_changes_and_never_invert_an_already_matching_surface() {
    let mut arrangement = Arrangement {
        entries: vec![layout::OptionRow {
            id: 0,
            title: "",
            action: Action::Layout(L::Visible),
            split: false,
            checked: true,
            enabled: true,
        }],
        ..Default::default()
    };
    let old = State { flags: 0, size: 48 };
    let hidden = State {
        flags: FWF_NOICONS.0 as u32,
        ..old
    };
    assert_eq!(old.change(hidden, &arrangement, false), Some(L::Visible));
    arrangement.entries[0].checked = false;
    assert_eq!(old.change(hidden, &arrangement, false), None);
    assert_eq!(hidden.change(old, &arrangement, false), Some(L::Visible));
    assert_eq!(old.change(old, &arrangement, false), None);
    for (size, value) in [(32, IconSize::Small), (96, IconSize::Large)] {
        assert_eq!(
            old.change(State { size, ..old }, &arrangement, false),
            Some(L::Size(value))
        );
    }
}

#[test]
fn reselecting_checked_size_repairs_host_zoom_without_guessing_a_toggle() -> AppResult<()> {
    use windows::core::w;
    crate::check::menus::private(|| {
        let menu = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
        unsafe {
            for id in 1..=3 {
                AppendMenuW(menu.0, MF_STRING, id, w!("测试项")).map_err(error)?;
            }
            CheckMenuRadioItem(menu.0, 1, 2, 2, MF_BYCOMMAND.0).map_err(error)?;
            CheckMenuItem(menu.0, 3, MF_CHECKED.0);
        }
        assert!(!checked_radio(menu.0, 1));
        assert!(!checked_radio(menu.0, 3));
        let reselected = checked_radio(menu.0, 2);
        assert!(reselected);
        let state = State { flags: 0, size: 48 };
        let mut arrangement = Arrangement {
            entries: vec![layout::OptionRow {
                id: 0,
                title: "",
                action: Action::Layout(L::Size(IconSize::Large)),
                split: false,
                checked: true,
                enabled: true,
            }],
            ..Default::default()
        };
        let expected = L::Size(IconSize::Medium);
        assert_eq!(
            state.change(state, &arrangement, reselected),
            Some(expected)
        );
        arrangement.entries[0].action = Action::Layout(expected);
        assert_eq!(state.change(state, &arrangement, reselected), None);
        Ok(())
    })
}
