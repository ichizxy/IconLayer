//! Live layout and drag with anonymous, physical Explorer anchors from the 144-DPI
//! fixture comparison. This host has no HWND, files, native input, or Shell access.
use super::*;
use crate::{
    desktop::Raster,
    input::{Grid, Limits},
    shell::{MenuAccess, PropertiesCommand},
};
use windows::Win32::{
    Foundation::{COLORREF, RECT},
    UI::Shell::IContextMenu,
};

#[path = "drag_hwnd_check.rs"]
mod drag_hwnd_check;

const fn p(x: i32, y: i32) -> Point {
    Point { x, y }
}

// IFolderView positions are icon X anchors and cell Y anchors, not hit boxes.
const A: Point = p(1055, 1052);
const B: Point = p(1170, 1052);
const C: Point = p(1055, 1202);
const STEP: Point = p(115, 150);

struct ReplayHost<'a> {
    seeds: &'a [(Point, bool)],
}

impl Host for ReplayHost<'_> {
    fn is_live(&self) -> bool {
        true
    }
    fn profile(&self, area: Area, dpi: u32) -> Result<Profile> {
        assert_eq!(dpi, 144);
        let mut font = LOGFONTW {
            lfHeight: -18,
            ..Default::default()
        };
        for (slot, ch) in font.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
            *slot = ch;
        }
        Ok(Profile {
            dpi,
            icon: 74,
            inset: p(20, 5),
            grid: Grid {
                bounds: Rect {
                    left: 0,
                    top: 0,
                    right: area.work.right - area.work.left,
                    bottom: area.work.bottom - area.work.top,
                },
                origin: p(0, 2),
                step: STEP,
            },
            limits: Limits {
                double_ms: 500,
                double_width: 4,
                double_height: 4,
                drag_width: 4,
                drag_height: 4,
                single_click: false,
            },
            font,
            text_color: COLORREF(0x00ff_ffff),
            text_shadow: true,
            checkboxes: true,
        })
    }
    fn background(&self, _: Area) -> Result<Background> {
        Ok(Background::transparent())
    }
    fn item_paths(&self) -> Result<Vec<PathBuf>> {
        Ok((0..self.seeds.len())
            .map(|id| PathBuf::from(format!("fixture-{id}")))
            .collect())
    }
    fn entries(&self, icons: i32, ids: &mut Ids) -> Result<Vec<Entry>> {
        assert_eq!(icons, 74);
        Ok(self
            .item_paths()?
            .into_iter()
            .zip(self.seeds)
            .map(|(path, &(position, folder))| Entry {
                id: ids.id(&path),
                name: path.to_string_lossy().into_owned(),
                path,
                folder,
                icon: Raster {
                    width: icons as u32,
                    height: icons as u32,
                    bytes: vec![255; (4 * icons * icons) as usize],
                },
                native_position: Some(position),
            })
            .collect())
    }
    fn folder_icon(&self, _: &Path, _: i32) -> Result<Raster> {
        unreachable!("drag replay does not load files")
    }
    fn menu(&self, _: HWND, _: Option<&[PathBuf]>) -> Result<IContextMenu> {
        unreachable!("drag replay does not call Shell")
    }
    fn menu_access(&self, _: Option<&[PathBuf]>) -> MenuAccess {
        unreachable!("drag replay does not call Shell")
    }
    fn properties(
        &self,
        _: HWND,
        _: &[PathBuf],
        _: &IContextMenu,
        _: PropertiesCommand,
        _: POINT,
    ) -> Result<()> {
        unreachable!("drag replay does not call Shell")
    }
    fn open(&self, _: HWND, _: &[PathBuf]) -> Result<()> {
        unreachable!("drag replay does not call Shell")
    }
    fn drag(&self, _: HWND, _: &[PathBuf], _: &Path) -> Result<FolderDrag> {
        unreachable!("drag replay does not call Shell")
    }
}

fn replay(seeds: &[(Point, bool)], work_x: i32, work_y: i32) -> Model {
    let work = RECT {
        left: work_x,
        top: work_y,
        right: work_x + 2560,
        bottom: work_y + 1394,
    };
    let mut model = Model::new(
        &ReplayHost { seeds },
        Area {
            work,
            monitor: work,
        },
        144,
    )
    .unwrap();
    model.send(Event::Focus(true));
    model
}

fn start(model: &mut Model, at: Point) {
    assert_eq!(
        model.send(Event::LeftDown(at, Modifiers::default(), 100)),
        None
    );
    assert!(model.input.tracking());
}

fn release(model: &mut Model, at: Point) -> Option<Action> {
    let action = model.send(Event::LeftUp(at, Modifiers::default(), 150));
    if let Some(Action::Reorder(placements)) = &action {
        model.reorder(placements).unwrap();
    }
    assert!(!model.input.tracking());
    assert!(model.input.drag().is_none());
    action
}

#[test]
fn live_drag_lands_in_the_same_blank_cell_no_matter_where_the_icon_is_grabbed() {
    for grab_x in [65, 8] {
        let mut model = replay(&[(A, false)], 0, 0);
        assert_eq!(model.positions[&0], p(1035, 1052));
        assert_eq!(model.visuals[0].icon.left, A.x);
        assert_eq!(model.visuals[0].icon.top, A.y + 5);
        let grab = p(A.x + grab_x, A.y + 40);
        let delta = 65;
        start(&mut model, grab);
        model.send(Event::Move(p(grab.x + delta, grab.y), Modifiers::default()));
        let preview = model.input.drag().unwrap().clone();
        assert_eq!(
            preview.delta,
            p(delta, 0),
            "the image already follows the mouse"
        );
        let action = release(&mut model, p(grab.x + delta, grab.y));
        println!(
            "grab_x={grab_x} delta={:?} release={action:?} cell={:?}",
            preview.delta, model.positions[&0]
        );
        assert_eq!(
            model.positions[&0],
            p(B.x - 20, B.y),
            "grab x = {grab_x}, ghost delta = {:?}, release = {action:?}",
            preview.delta
        );
        assert_eq!(
            preview.placements,
            vec![Placement {
                id: 0,
                cell: p(B.x - 20, B.y)
            }]
        );
    }
}

#[test]
fn live_drag_uses_the_release_point_even_when_the_last_move_predates_the_snap() {
    let mut model = replay(&[(A, false)], 0, 0);
    let grab = p(A.x + 8, A.y + 40);
    let plain = Modifiers::default();
    start(&mut model, grab);
    model.send(Event::Move(p(grab.x + 3, grab.y), plain));
    assert!(model.input.drag().is_none());
    model.send(Event::Move(p(grab.x + 4, grab.y), plain));
    assert_eq!(model.input.drag().unwrap().delta, p(4, 0));
    model.send(Event::Move(p(grab.x + 57, grab.y), plain));
    assert!(model.input.drag().unwrap().placements.is_empty());
    // 58 physical pixels is the first whole pixel past the midpoint of a
    // 115-pixel cell. WM_LBUTTONUP can be newer than WM_MOUSEMOVE.
    assert_eq!(
        release(&mut model, p(grab.x + 58, grab.y)),
        Some(Action::Reorder(vec![Placement {
            id: 0,
            cell: p(B.x - 20, B.y)
        }]))
    );
    assert_eq!(model.visuals[0].icon.left, B.x);
}

#[test]
fn live_group_drag_keeps_relative_positions_with_offset_work_area_and_edges() {
    const OFFSET: Point = p(-2560, 47);
    let mut model = replay(
        &[
            (p(A.x + OFFSET.x, A.y + OFFSET.y), false),
            (p(C.x + OFFSET.x, C.y + OFFSET.y), false),
        ],
        OFFSET.x,
        OFFSET.y,
    );
    let a = p(A.x + 8, A.y + 40);
    let c = p(C.x + 8, C.y + 40);
    let plain = Modifiers::default();
    let ctrl = Modifiers {
        ctrl: true,
        ..plain
    };
    for (at, mods, time) in [(a, plain, 0), (c, ctrl, 50)] {
        assert!(model.send(Event::LeftDown(at, mods, time)).is_none());
        assert!(model.send(Event::LeftUp(at, mods, time + 10)).is_none());
    }
    assert_eq!(model.positions[&0], p(1035, 1052));
    assert_eq!(model.positions[&1], p(1035, 1202));
    assert_eq!(model.input.selected().len(), 2);

    start(&mut model, a);
    let edge = p(2559, a.y + 90);
    model.send(Event::Move(edge, plain));
    let preview = model.input.drag().unwrap().clone();
    assert_eq!(preview.delta, p(edge.x - a.x, 90));
    assert_eq!(
        preview.placements,
        vec![
            Placement {
                id: 0,
                cell: p(2415, 1052)
            },
            Placement {
                id: 1,
                cell: p(2415, 1202)
            },
        ]
    );
    assert_eq!(
        release(&mut model, edge),
        Some(Action::Reorder(preview.placements))
    );
    assert_eq!(model.visuals[0].icon.left, 2435);
    assert_eq!(
        model.visuals[1].icon.top - model.visuals[0].icon.top,
        STEP.y
    );
    assert_eq!(model.input.selected().len(), 2);
    let placed = model.positions.clone();

    // Leaving the work-area viewport cannot commit into the neighbor screen.
    let grab = p(2443, a.y);
    start(&mut model, grab);
    let outside = p(2600, a.y);
    model.send(Event::Move(outside, plain));
    assert!(model.input.drag().unwrap().placements.is_empty());
    assert_eq!(release(&mut model, outside), None);
    assert_eq!(model.positions, placed);

    // Returning into the source cell clears the outline and makes release a no-op.
    start(&mut model, grab);
    model.send(Event::Move(p(grab.x - 65, grab.y), plain));
    assert_eq!(model.input.drag().unwrap().placements.len(), 2);
    model.send(Event::Move(grab, plain));
    assert!(model.input.drag().unwrap().placements.is_empty());
    assert_eq!(release(&mut model, grab), None);
    assert_eq!(model.positions, placed);
}

#[test]
fn live_drag_does_not_treat_an_unselected_items_hit_area_as_empty() {
    let mut model = replay(&[(A, false), (B, false)], 0, 0);
    let grab = p(A.x + 8, A.y + 40);
    let over_b = p(grab.x + STEP.x, grab.y);
    start(&mut model, grab);
    model.send(Event::Move(over_b, Modifiers::default()));
    assert!(model.input.drag().unwrap().placements.is_empty());
    assert_eq!(release(&mut model, over_b), None);
    assert_eq!(model.positions[&0], p(1035, 1052));
    assert_eq!(model.positions[&1], p(1150, 1052));
}
