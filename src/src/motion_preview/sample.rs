//! One projection for live interaction and the offline filmstrip. Only
//! the latter needs real sample files to exercise thumbnail loading.
mod art;

use crate::{
    AppResult, Item,
    model::{Desktop, IconSize, LayoutAction, LayoutItem, ObjectKey, Rect},
    pixels::Image,
    render::{Background, Canvas, Contrast},
    screens::{Layout, Monitor},
    settings::{Design, Preferences},
    shelf::{Layout as Shape, Placement, Workspace},
    shell::Images,
};
pub(crate) use art::postcard;

pub(super) const WIDTH: i32 = 560;
pub(super) const HEIGHT: i32 = 384;

// Three groups of eight: two pages and a Dock.
pub(crate) const ITEMS: [&str; 24] = [
    "项目",
    "日程.txt",
    "海岸.png",
    "归档",
    "草稿.txt",
    "峡谷.png",
    "素材",
    "随笔.txt",
    "山林.png",
    "胶卷",
    "落日.png",
    "旅行",
    "海湾.png",
    "清单.txt",
    "样片",
    "绿洲.png",
    "收件箱",
    "远山.png",
    "周报.txt",
    "文档",
    "暮色.png",
    "笔记.txt",
    "收藏",
    "海风.png",
];

pub(crate) fn layout(dpi: u32) -> Layout {
    let px = |dip: i32| dip * dpi as i32 / 96;
    let bounds = Rect {
        right: px(WIDTH),
        bottom: px(HEIGHT),
        ..Default::default()
    };
    Layout {
        bounds,
        monitors: vec![Monitor {
            id: "stage".into(),
            work: bounds,
            dpi,
        }],
    }
}

pub(crate) fn desktop(
    layout: &Layout,
    items: &[Item],
    rows: Vec<LayoutItem>,
    design: Design,
    animate: bool,
) -> AppResult<Desktop> {
    let mut desktop = Desktop::listed(rows, Default::default());
    layout.reflow(items, false, &mut desktop)?;
    let mut ws = Workspace::default();
    let place = |width, height| Placement {
        screen: "stage".into(),
        x: (WIDTH - width) / 2,
        y: 32,
        width,
        height,
    };
    let grid = ws.create(Shape::Grid, "工作", place(384, 208))?;
    let first = ws.panel(grid).unwrap().active;
    let second = ws.add_tab(grid, "图库")?;
    let dock = ws.create(Shape::Dock, "常用", place(512, 80))?;
    let tabs = [first, second, ws.panel(dock).unwrap().active];
    for (i, tab) in tabs.into_iter().enumerate() {
        let ids = (i * 8..i * 8 + 8).collect::<Vec<_>>();
        ws.move_items(desktop.layout_items(), &ids, Some(tab), 0)?;
    }
    // move_items activates the target tab. Set the loop origin last.
    ws.activate(first)?;
    for panel in &mut ws.panels {
        panel.style.reset(design);
    }
    desktop.board.set_design(design);
    desktop.install_board(ws, &layout.monitors, animate);
    Ok(desktop)
}

pub(crate) struct Stage {
    pub desktop: Desktop,
    pub canvas: Canvas,
    pub dpi: u32,
    items: Vec<Item>,
    images: Images,
    art: Vec<Option<Image>>,
}

fn canvas(layout: &Layout, layered: bool) -> AppResult<Canvas> {
    let contrast = Contrast::detect();
    let bg = if layered {
        Background::Transparent
    } else {
        contrast.map_or(Background::Preview, |hc| Background::Solid(hc.window))
    };
    let mut canvas = Canvas::new(layout.bounds, bg)?;
    canvas.contrast = contrast;
    Ok(canvas)
}

impl Stage {
    #[cfg(test)]
    pub(super) fn verify_artwork(&self, s: &crate::model::board::Slot) {
        let cached = self.images.peek(s.id, s.image_size);
        assert!(cached.data == self.art[s.id].as_ref().unwrap().data);
    }

    pub fn new(dpi: u32, animate: bool) -> AppResult<Self> {
        Self::build(dpi, animate, false)
    }

    pub(super) fn build(dpi: u32, animate: bool, layered: bool) -> AppResult<Self> {
        // No paths, file enumeration, thumbnail worker or live stores.
        let images = Images::copy_sample_folder(0, 48)?;
        let mut items = Vec::new();
        let mut rows = Vec::new();
        let mut art = Vec::new();
        for (i, name) in ITEMS.into_iter().enumerate() {
            let (title, image) = match name.rsplit_once('.') {
                Some((title, "png")) => (title, Some(postcard(name))),
                Some((title, _)) => (title, None),
                None => (name, Some(images.peek(0, 48).clone())),
            };
            items.push(Item {
                name: title.into(),
                source: Default::default(),
            });
            rows.push(LayoutItem {
                key: Some(ObjectKey {
                    identity: i.to_le_bytes().to_vec(),
                    leaf: name.as_bytes().to_vec(),
                }),
                unresolved_leaf: None,
                name: title.into(),
                kind: name
                    .rsplit_once('.')
                    .map_or_else(|| "1".into(), |(_, ext)| format!("2{ext}")),
                modified: Some(134_425_815_000_000_000 - i as u64 * 606_000_000_000),
                size: name
                    .rsplit_once('.')
                    .map(|(_, ext)| (i as u64 + 1) * if ext == "png" { 538_142 } else { 1054 }),
            });
            art.push(image);
        }
        let layout = layout(dpi);
        let canvas = canvas(&layout, layered)?;
        let mut desktop = desktop(
            &layout,
            &items,
            rows,
            Design::INITIAL,
            animate && canvas.contrast.is_none(),
        )?;
        if layered {
            let mut workspace = desktop.board.workspace().clone();
            for panel in &mut workspace.panels {
                panel.style.transparency = 40;
            }
            desktop.set_workspace(workspace);
        }
        Ok(Self {
            desktop,
            canvas,
            dpi,
            items,
            images,
            art,
        })
    }

    /// The board owns local typography and icon sizes. Global desktop
    /// options apply to loose samples, never to those local overrides.
    pub fn apply(&mut self, prefs: &Preferences) -> AppResult<()> {
        let d = &mut self.desktop;
        let size = prefs.size.unwrap_or(IconSize::Medium);
        // The fixed sample must also hold all 24 icons when unpacked.
        // Retain the session choice if this particular grid is too small.
        if d.view().size != size && d.can_apply(LayoutAction::Size(size)) {
            d.set_icon_size(prefs.size)?;
        }
        if d.label_font() != &prefs.label_font || d.labels_visible() != prefs.show_labels {
            layout(self.dpi).apply_labels(&self.items, d, &prefs.label_font, prefs.show_labels)?;
        }
        d.set_checkboxes(prefs.checkboxes);
        self.images.set_badges(prefs.badges);
        self.canvas.icons = std::sync::Arc::new(prefs.icons.clone());
        self.canvas.label_style = prefs.label_style;
        if d.board.design() != prefs.mode.design() {
            d.board.set_design(prefs.mode.design());
            d.sync_board();
        }
        Ok(())
    }

    pub fn reflow(
        &mut self,
        dpi: u32,
        animate: bool,
        prefs: &Preferences,
        layered: bool,
    ) -> AppResult<()> {
        let layout = layout(dpi);
        if dpi != self.dpi {
            self.desktop.cancel();
            layout.reflow(&self.items, prefs.checkboxes, &mut self.desktop)?;
            self.dpi = dpi;
        }
        self.canvas = canvas(&layout, layered)?;
        self.desktop
            .board
            .set_motion(animate && self.canvas.contrast.is_none());
        self.desktop.sync_board();
        self.apply(prefs)
    }

    pub fn draw(&mut self, focused: bool, daylight: u8) -> AppResult<()> {
        // Keys are stable through a zoom but may change on DPI/style edits,
        // transfers between panels, or a drop onto the empty stage.
        let live = self
            .desktop
            .frames()
            .into_iter()
            .map(|f| (f.id, f.image_size));
        // A folded page can be browsed without ever exposing a live slot.
        // Warm its real artwork too, without creating a phantom file hit.
        let paint = self
            .desktop
            .board
            .frames()
            .iter()
            .flat_map(|p| p.artwork())
            .map(|s| (s.id, s.image_size));
        for (id, size) in live.chain(paint) {
            if let Some(image) = &self.art[id] {
                self.images.cache_sample(id, size, image);
            }
        }
        self.canvas
            .draw_preview(&self.desktop, &mut self.images, focused, daylight)
    }
}

#[test]
fn relight_reverses_two_rendered_skies_and_discards_changed_selection() -> AppResult<()> {
    crate::check::menus::private(|| {
        let mut stage = Stage::new(96, true)?;
        // A synthetic style animation at launch would arm the window
        // clock on the original monitor before the first user action.
        assert!(!stage.desktop.board.animating());
        let colors = ui_core::Design::INITIAL.initial_panel_colors().unwrap();
        for panel in &stage.desktop.board.workspace().panels {
            assert_eq!((panel.style.tint, panel.style.accent), colors);
        }
        if stage.canvas.contrast.is_some() {
            return Ok(());
        }
        stage.draw(true, 0)?;
        let dusk = stage.canvas.dib.image();
        stage.draw(true, 255)?;
        let dawn = stage.canvas.dib.image();
        assert!(dusk.data != dawn.data);
        for light in [136, 23, 136, 0] {
            stage.draw(true, light)?;
            let pixels = stage.canvas.dib.pixels();
            let t = u32::from(light) + u32::from(light > 127);
            for ((&p, &a), &b) in pixels.iter().zip(&dusk.data).zip(&dawn.data) {
                for shift in [0, 8, 16, 24] {
                    let channel = |pixel: u32| (pixel >> shift) & 255u32;
                    assert_eq!(
                        channel(p),
                        (channel(a) * (256 - t) + channel(b) * t + 128) / 256
                    );
                }
            }
        }
        stage.draw(true, 51)?;
        let before = stage.canvas.dib.image();
        stage.desktop.select_item(2);
        stage.draw(true, 51)?;
        assert!(stage.canvas.dib.pixels() != before.data);
        let selected = stage.canvas.dib.image();
        let mut fresh = Stage::new(96, true)?;
        fresh.desktop.select_item(2);
        fresh.draw(true, 51)?;
        assert!(fresh.canvas.dib.pixels() == selected.data);
        Ok(())
    })
}
