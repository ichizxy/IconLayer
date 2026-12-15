use super::*;
use crate::{
    model::board::PanelFrame,
    motion_preview::sample::{self, ITEMS},
    shelf::Layout as Shape,
};

pub(super) fn setup(root: &Path, dpi: u32, design: Design) -> AppResult<(Desktop, Rect, Images)> {
    let dir = root.join("samples");
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let source = Bound::directory(&dir)?;
    let _pin = source.lock_directory()?;
    let mut items = Vec::new();
    let mut rows = Vec::new();
    let mut sources = Vec::new();
    for name in ITEMS {
        let path = dir.join(name);
        let title = match name.rsplit_once('.') {
            Some((title, "png")) => {
                sample::postcard(name).write(new_file(&path)?)?;
                title
            }
            Some((title, _)) => {
                new_file(&path)?
                    .write_all(b"Motion sample")
                    .map_err(|e| e.to_string())?;
                title
            }
            None => {
                std::fs::create_dir(&path).map_err(|e| e.to_string())?;
                name
            }
        };
        let bound = source.child(&path)?;
        rows.push(bound.layout_item(title, path.as_os_str()));
        sources.push(bound);
        items.push(Item {
            name: title.into(),
            source: path.into_os_string(),
        });
    }

    let layout = sample::layout(dpi);
    let bounds = layout.bounds;
    let desktop = sample::desktop(&layout, &items, rows, design, true)?;
    let mut images = Images::bound(sources, true)?;
    let sizes = [Shape::Grid, Shape::Dock].map(|shape| {
        let slots = &frame(&desktop, shape).slots;
        assert_eq!(slots.len(), 8);
        slots[0].image_size
    });
    warm(&mut images, items.len(), &sizes)?;
    Ok((desktop, bounds, images))
}

// A tab click raises its host, so layer indices are not stable.
fn frame(d: &Desktop, shape: Shape) -> &PanelFrame {
    d.board
        .frames()
        .iter()
        .find(|p| p.style.layout == shape)
        .unwrap()
}

pub(super) fn geometry(d: &Desktop) -> [i32; 5] {
    let grid = frame(d, Shape::Grid);
    let slots = &frame(d, Shape::Dock).slots;
    [
        width(grid.bounds),
        height(grid.bounds),
        grid.indicator.map_or(-1, |r| r.left),
        width(slots[1].icon),
        width(slots[6].icon),
    ]
}

#[derive(Clone, Copy)]
pub(super) enum Input {
    Rest,
    Page(usize),
    Fold(bool),
    Peek,
    Retract,
    Hover(Point),
    Sweep(Point),
    Leave,
}

pub(super) fn timeline(d: &Desktop, compare: bool) -> Vec<(&'static str, u32, Input)> {
    let dock = frame(d, Shape::Dock);
    let left = center(dock.slots[1].icon);
    let right = center(dock.slots[6].icon);
    let hold = frame(d, Shape::Grid)
        .style
        .duration_ms
        .max(dock.style.duration_ms) as u32
        + 100;
    let mut plan = vec![
        ("ready", 120, Input::Rest),
        ("page", hold, Input::Page(1)),
        ("fold", hold, Input::Fold(true)),
    ];
    if compare {
        plan.extend([
            ("peek", hold, Input::Peek),
            ("retract", hold, Input::Retract),
        ]);
    }
    plan.extend([
        ("open", hold, Input::Fold(false)),
        ("dock", hold, Input::Hover(left)),
        ("sweep", 35, Input::Sweep(right)),
        ("reverse", hold, Input::Hover(left)),
        ("leave", hold, Input::Leave),
        ("return", hold, Input::Page(0)),
        ("rest", hold, Input::Leave),
    ]);
    plan
}

impl Input {
    pub(super) fn apply(self, d: &mut Desktop) -> AppResult<bool> {
        match self {
            Self::Rest => return Ok(false),
            Self::Page(_) | Self::Fold(_) => {
                let grid = frame(d, Shape::Grid);
                let at = center(match self {
                    Self::Page(i) => {
                        verify!(grid.active != grid.tabs[i].id);
                        grid.tabs[i].bounds
                    }
                    _ => grid.fold.ok_or("missing fold control")?,
                });
                verify!(d.board.down(at) && d.board.up(at)?.is_none());
                d.sync_board();
            }
            Self::Hover(at) | Self::Sweep(at) => {
                d.move_to(at);
            }
            Self::Peek => {
                let rail = center(frame(d, Shape::Grid).grip);
                d.move_to(rail);
            }
            Self::Leave | Self::Retract => d.leave(),
        }
        Ok(true)
    }

    pub(super) fn check(self, d: &Desktop) -> AppResult<()> {
        let grid = frame(d, Shape::Grid);
        let [_, _, _, left, right] = geometry(d);
        verify!(
            d.board
                .frames()
                .iter()
                .all(|p| p.design == d.board.design())
        );
        verify!(d.board.animating() == matches!(self, Self::Sweep(_)));
        match self {
            Self::Page(i) => verify!(grid.active == grid.tabs[i].id && grid.slots.len() == 8),
            Self::Fold(fold) => verify!(grid.collapsed == fold && grid.slots.is_empty() == fold),
            Self::Peek | Self::Retract => {
                let preview = matches!(self, Self::Peek) && grid.design.panel_motion().preview;
                verify!(grid.collapsed && grid.slots.is_empty());
                verify!(grid.paint.peek.is_empty() != preview && grid.paint.slots.is_empty());
            }
            Self::Hover(_) => verify!(left > right),
            Self::Sweep(_) => verify!(right > width(frame(d, Shape::Dock).slots[3].icon)),
            Self::Leave | Self::Rest => verify!(left == right),
        }
        Ok(())
    }
}
