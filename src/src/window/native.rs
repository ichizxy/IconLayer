//! Explorer supplies only geometry. File operations and Shell images keep
//! the identities verified by the independent directory/namespace scan.
use super::*;
use crate::{
    model::NativeLayout,
    shell::native::{self, Position},
};
use std::collections::HashMap;

impl Listing {
    fn native_points(rows: &[Entry], positions: &[Position]) -> Vec<Option<Point>> {
        // Exact keys distinguish case-sensitive siblings. A spelling variant
        // may match only one row, never the first namesake or a file ID.
        let mut exact = HashMap::new();
        let mut folded = HashMap::new();
        for (id, row) in rows.iter().enumerate() {
            for key in [&row.parsing, &row.item.source] {
                if key.is_empty() {
                    continue;
                }
                let unique = |prior: &mut Option<usize>| {
                    if *prior != Some(id) {
                        *prior = None;
                    }
                };
                exact.entry(key).and_modify(unique).or_insert(Some(id));
                folded
                    .entry(key.to_ascii_lowercase())
                    .and_modify(unique)
                    .or_insert(Some(id));
            }
        }
        let mut points = vec![None; rows.len()];
        for position in positions {
            if let Some(&Some(id)) = exact
                .get(&position.parsing)
                .or_else(|| folded.get(&position.parsing.to_ascii_lowercase()))
            {
                // A second claim counts as an extra Explorer item below.
                points[id].get_or_insert(position.point);
            }
        }
        points
    }

    pub(super) fn native_desktop(
        rows: Vec<Entry>,
        source: &mut Source,
        view: &native::Layout,
        layout: &Layout,
        checkboxes: bool,
        review: bool,
    ) -> HostResult<(Self, Desktop)> {
        let anchors = Self::native_points(&rows, &view.items);
        let matched = anchors.iter().flatten().count();
        let filtered = rows.len() - matched;
        let missing = view.items.len() - matched;
        if missing != 0 || matched == 0 && filtered != 0 {
            return Err(format!(
                "原生桌面布局无法逐项确认：{matched}/{}，未接管",
                view.items.len()
            )
            .into());
        }
        // SHGetDesktopFolder lists more than the live view. Omit those
        // entries on later scans too, without hiding newly created files.
        let mut points = Vec::with_capacity(matched);
        let mut visible = Vec::with_capacity(matched);
        for (row, point) in rows.into_iter().zip(anchors) {
            if point.is_some() {
                points.push(point);
                visible.push(row);
            } else {
                source.omit_initial(row);
            }
        }
        let list = Self::collect(visible);
        let mut desktop = Desktop::listed_native(
            list.rows(source, false, true),
            NativeLayout {
                points: points.clone(),
                icon: view.icon,
                step: view.step,
                grid: view.grid,
                auto: view.auto,
            },
        )?;
        layout.reflow(list.items(), checkboxes, &mut desktop)?;
        let error = max_px_error(&desktop, &points, view.icon);
        let extra = list.items().len().saturating_sub(matched);
        let maximum = error.map_or_else(|| "null".into(), |n| n.to_string());
        let mode = if review { "test-desktop" } else { "takeover" };
        println!(
            r#"{{"layout":"{mode}","native":{},"matched":{matched},"missing":{missing},"extra":{extra},"filtered":{filtered},"step":[{},{}],"icon":{},"grid":{},"auto":{},"max_px_error":{maximum}}}"#,
            view.items.len(),
            view.step.x,
            view.step.y,
            view.icon,
            view.grid,
            view.auto,
        );
        let actual = desktop.view();
        if error.is_some_and(|px| px != 0)
            || actual.grid != view.grid
            || actual.auto != view.auto
            || !actual.visible
        {
            return Err("首帧位置、尺寸或排列方式与原生桌面不符，未接管".into());
        }
        Ok((list, desktop))
    }
}

fn max_px_error(desktop: &Desktop, points: &[Option<Point>], icon: i32) -> Option<u32> {
    points
        .iter()
        .enumerate()
        .filter_map(|(id, &point)| {
            let point = point?;
            let r = desktop.icon_frame(id).icon;
            Some(
                point
                    .x
                    .abs_diff(r.left)
                    .max(point.y.abs_diff(r.top))
                    .max(icon.abs_diff(r.right - r.left))
                    .max(icon.abs_diff(r.bottom - r.top)),
            )
        })
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::Rect, screens::Monitor};

    fn fixture() -> (Vec<Entry>, native::Layout, Layout) {
        let entries = [
            (r"C:\Shared\same.lnk", r"C:\Shared\same.lnk"),
            (r"C:\User\same.lnk", r"::{Link}\same.lnk"),
            ("::{Computer}", "::{Computer}"),
        ];
        let listing = entries
            .map(|(source, parsing)| Entry {
                item: Item {
                    name: "Same".into(),
                    source: source.into(),
                },
                version: None,
                parsing: parsing.into(),
            })
            .into();
        let view = native::Layout {
            items: [
                ("::{COMPUTER}", 607, 310),
                (entries[1].1, 225, 275),
                (entries[0].0, 423, 110),
            ]
            .map(|(key, x, y)| Position {
                parsing: key.into(),
                point: Point { x, y },
            })
            .into(),
            icon: 48,
            step: Point { x: 77, y: 100 },
            grid: false,
            auto: false,
        };
        let bounds = Rect {
            right: 960,
            bottom: 640,
            ..Rect::default()
        };
        let layout = Layout {
            bounds,
            monitors: vec![Monitor {
                id: "fixture".into(),
                work: bounds,
                dpi: 96,
            }],
        };
        (listing, view, layout)
    }

    fn fixture_source() -> AppResult<Source> {
        Source::new(
            &[Item {
                name: "fixture".into(),
                source: std::env::current_exe().unwrap().into(),
            }],
            false,
        )
    }

    #[test]
    fn each_start_uses_the_new_view_but_rescan_keeps_the_current_drag() -> AppResult<()> {
        let (rows, mut view, layout) = fixture();
        let mut source = fixture_source()?;
        let (list, mut desktop) =
            Listing::native_desktop(rows.clone(), &mut source, &view, &layout, false, false)?;
        let expected = [2, 1, 0].map(|id| Some(view.items[id].point));
        assert_eq!(max_px_error(&desktop, &expected, 48), Some(0));
        assert_eq!(max_px_error(&desktop, &expected, 51), Some(3));
        let start = Point { x: 447, y: 134 };
        let dest = Point { x: 751, y: 430 };
        desktop.down(start, Mods::default());
        desktop.up(dest);
        assert_eq!(desktop.hit(dest), Some(0));
        let mapping = [Some(0), Some(1), Some(2)];
        let mut next = desktop.relisted(list.rows(&source, false, false), &mapping)?;
        layout.reflow(list.items(), false, &mut next)?;
        desktop.replace(next, &mapping)?;
        assert_eq!(desktop.hit(dest), Some(0));
        assert_ne!(max_px_error(&desktop, &expected, 48), Some(0));

        view.items[1].parsing = list.items()[1].source.clone();
        view.items[2].point = Point { x: 501, y: 205 };
        view.grid = true;
        for review in [true, false] {
            let (_, fresh) =
                Listing::native_desktop(rows.clone(), &mut source, &view, &layout, false, review)?;
            assert!(fresh.view().grid);
            assert_eq!(max_px_error(&fresh, &expected, 48), Some(95));
            assert_eq!(fresh.icon_frame(0).icon.left, 501);
        }
        Ok(())
    }

    #[test]
    fn hidden_namespace_stays_hidden_but_new_rows_join_on_rescan() -> AppResult<()> {
        let (mut rows, mut view, layout) = fixture();
        let mut source = fixture_source()?;
        view.items.remove(0);
        let (list, _) =
            Listing::native_desktop(rows.clone(), &mut source, &view, &layout, false, false)?;
        assert_eq!(list.items().len(), 2);
        let mut new_file = rows[0].clone();
        new_file.item.source = r"C:\User\added.lnk".into();
        new_file.parsing = new_file.item.source.clone();
        rows.push(new_file);
        source.unique(&mut rows);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2].item.source, r"C:\User\added.lnk");

        let build = |view: &native::Layout| {
            Listing::native_desktop(
                rows.clone(),
                &mut fixture_source()?,
                view,
                &layout,
                false,
                false,
            )
        };
        view.items.push(Position {
            parsing: "Same".into(),
            point: Point { x: 60, y: 200 },
        });
        assert!(build(&view).is_err());
        view.items[2].parsing = list.items()[1].source.clone();
        assert!(build(&view).is_err());
        view.items.clear();
        assert!(build(&view).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "read-only Explorer metadata and frame comparison; no window or session"]
    fn compare_live_starts() -> AppResult<()> {
        use windows::Win32::UI::HiDpi::*;
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
            .map_err(error)?;
        let _com = shell::Apartment::enter()?;
        for review in [false, true] {
            let layout = Layout::physical()?;
            let mut source = Source::new(&[], true).map_err(|_| "桌面位置不可用")?;
            let rows = source.initial(Vec::new())?;
            let (checkboxes, _) = shell::live_preferences();
            let view = native::read()?;
            let (list, desktop) =
                Listing::native_desktop(rows, &mut source, &view, &layout, checkboxes, review)?;
            assert!(!view.items.is_empty());
            assert_eq!(desktop.frames().len(), view.items.len());
            let refreshed = source.read();
            assert_eq!(refreshed.len(), list.items().len());
            assert!(
                Listing::native_points(&refreshed, &view.items)
                    .iter()
                    .all(Option::is_some)
            );
        }
        Ok(())
    }
}
