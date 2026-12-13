//! Production tray route and live layered DIB on an inactive Win32 desktop.
//! No Explorer takeover, actual notification icon, or global input.
use super::*;
use crate::window::{application, tray};
use organizer::{Bounds, BoxBackground, Command, Home, ItemPlacement, Position};

const FRAME: Rect = Rect {
    left: 0,
    top: 0,
    right: 800,
    bottom: 520,
};

#[test]
#[ignore = "uses the production renderer on a private non-input desktop"]
fn organizer_box_layers_native_witness() {
    std::thread::spawn(|| native_witness().map_err(|e| e.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

struct Popup(HMENU);
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

fn new_box_from_tray(probe: &Probe) -> Result<Vec<String>> {
    let menu = Popup(unsafe { CreatePopupMenu()? });
    tray::populate_menu(menu.0)?;
    let mut rows = Vec::new();
    let mut expected = None;
    for index in 0..unsafe { GetMenuItemCount(Some(menu.0)) }.max(0) as u32 {
        let mut label = [0; 96];
        let count = unsafe { GetMenuStringW(menu.0, index, Some(&mut label), MF_BYPOSITION) };
        if count == 0 {
            continue;
        }
        let label = String::from_utf16(&label[..count as usize])?;
        if label == "新建盒子…" {
            assert!(expected.is_none());
            assert_eq!(
                unsafe { GetMenuState(menu.0, index, MF_BYPOSITION) } & 0x03,
                0
            );
            expected = Some(unsafe { GetMenuItemID(menu.0, index.try_into()?) });
        }
        rows.push(label);
    }
    let id = expected.ok_or("production tray has no enabled new-box row")?;
    let action = tray::menu_action(id.try_into()?).ok_or("tray row has no production action")?;
    assert!(matches!(action, tray::TrayAction::NewBox));
    assert!(probe.state.model.borrow().geometry.panels.is_empty());
    application::dispatch_action(probe.hwnd, action);
    let mut queued = MSG::default();
    assert!(
        unsafe {
            PeekMessageW(
                &mut queued,
                Some(probe.hwnd),
                application::NEW_BOX,
                application::NEW_BOX,
                PM_REMOVE,
            )
        }
        .as_bool(),
        "tray did not queue the production command"
    );
    assert_eq!(queued.hwnd, probe.hwnd);
    application::create_box(probe.hwnd, &probe.state);
    assert_eq!(probe.state.model.borrow().geometry.panels.len(), 1);
    Ok(rows)
}

fn actual_frame(probe: &Probe) -> Result<Vec<u32>> {
    let mut model = probe.state.model.borrow_mut();
    model.paint(probe.hwnd, &*probe.host)?;
    let raw = model.render.presented_rgba(FRAME)?;
    assert_eq!(raw.len(), (FRAME.right * FRAME.bottom * 4) as usize);
    Ok(raw
        .chunks_exact(4)
        .map(|rgba| u32::from_le_bytes(rgba.try_into().unwrap()))
        .collect())
}

fn index(p: Point) -> usize {
    (p.y * FRAME.right + p.x) as usize
}
fn wallpaper(p: Point) -> [u8; 3] {
    let d = ((p.x + p.y) / 20 % 2) as u8 * 13;
    if p.x < 437 {
        [231 + d, 225 + d, 212 + d]
    } else if p.x < 553 {
        [16 + d, 21 + d, 35 + d]
    } else {
        [15 + d, 144 + d, 103 + d]
    }
}
fn composite(pixel: u32, background: [u8; 3]) -> u32 {
    let [r, g, b, a] = pixel.to_le_bytes();
    let blend = |fg: u8, bg: u8| {
        let behind = (u16::from(bg) * (255 - u16::from(a)) + 127) / 255;
        (u16::from(fg) + behind).min(255) as u8
    };
    u32::from_le_bytes([
        blend(r, background[0]),
        blend(g, background[1]),
        blend(b, background[2]),
        255,
    ])
}

fn fixture_icon(path: &Path, colors: [u32; 2]) -> Result<()> {
    let mut data = vec![0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 32, 0];
    for n in [4264u32, 22, 40, 32, 64] {
        data.extend(n.to_le_bytes());
    }
    data.extend([1, 0, 32, 0]);
    data.extend([0; 24]);
    for _ in 0..32 {
        for x in 0..32 {
            data.extend(colors[usize::from(x >= 11)].to_le_bytes());
        }
    }
    data.extend([0; 128]);
    Ok(fs::write(path, data)?)
}

fn center(rect: Rect) -> Point {
    Point {
        x: (rect.left + rect.right) / 2,
        y: (rect.top + rect.bottom) / 2,
    }
}

fn write_composite(out: &Path, name: &str, raw: &[u32]) -> Result<()> {
    let rendered = (FRAME.top..FRAME.bottom)
        .flat_map(|y| (FRAME.left..FRAME.right).map(move |x| Point { x, y }))
        .map(|p| composite(raw[index(p)], wallpaper(p)))
        .collect::<Vec<_>>();
    write_bitmap(&out.join(name), FRAME, &rendered)
}

fn fixture_row(snapshot: &Value, id: usize) -> &Value {
    snapshot["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"].as_u64() == Some(id as u64))
        .unwrap()
}
fn organizer_row<'a>(snapshot: &'a Value, id: &Value) -> &'a Value {
    snapshot["organizer"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == *id)
        .unwrap()
}

fn native_witness() -> Result<()> {
    let isolated = IsolatedDesktop::enter()?;
    assert_ne!(isolated.owned, isolated.input);
    unsafe { OleInitialize(None)? };
    let _com = Com;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT")).join(format!(
        "test/output/self-draw-desktop/box-layers-native-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(out.parent().unwrap())?;
    fs::create_dir(&out)?;
    let a = out.join("A-upper.ico");
    let b = out.join("B-lower.ico");
    fixture_icon(&a, [0xffff0078, 0xffff4031])?;
    fixture_icon(&b, [0xff24eae0, 0xff4776f0])?;
    let save = out.join("layout.json");
    let probe = Probe::new_in(&[&a, &b], true, Some(save.clone()))?;
    let baseline = actual_frame(&probe)?;
    let old_plus = Point { x: 774, y: 26 };
    let blank = baseline[index(old_plus)];
    assert_eq!(blank & 0x00ff_ffff, 0, "former + center is still painted");
    assert!(
        blank.to_le_bytes()[3] <= 1,
        "former + center has a visible contribution"
    );
    let rows = new_box_from_tray(&probe)?;
    let (id, a_id, a_render, b_id, b_stable) = {
        let model = probe.state.model.borrow();
        let a = model.entries.iter().find(|entry| entry.path == a).unwrap();
        let b = model.entries.iter().find(|entry| entry.path == b).unwrap();
        (
            model.geometry.panels[0].id,
            a.identity.clone(),
            a.id,
            b.id,
            b.identity.clone(),
        )
    };
    {
        let mut model = probe.state.model.borrow_mut();
        model.set_art(&*probe.host, a_id.clone(), Some(a.clone()))?;
        model.set_art(&*probe.host, b_stable.clone(), Some(b.clone()))?;
        model.commit_organizer(Command::SetBoxBounds {
            id,
            bounds: Bounds {
                x: 320,
                y: 95,
                width: 355,
                height: 315,
            },
        })?;
        model.commit_organizer(Command::Place {
            item: a_id,
            home: Home::Box(id),
        })?;
        let own = model
            .visuals
            .iter()
            .find(|v| v.item.id == a_render)
            .unwrap()
            .item
            .cell;
        let shift = model.profile.icon as i32 * 7 / 9;
        model.commit_organizer(Command::PlaceItems {
            items: vec![ItemPlacement {
                item: b_stable,
                position: Some(Position {
                    x: own.x + shift,
                    y: own.y,
                }),
            }],
            home: Home::Desktop,
            before: None,
        })?;
    }
    let (panel, header, body, a_icon, b_icon, b_before) = {
        let model = probe.state.model.borrow();
        let panel = &model.geometry.panels[0];
        let a = model
            .visuals
            .iter()
            .find(|v| v.item.id == a_render)
            .unwrap();
        let b = model.visuals.iter().find(|v| v.item.id == b_id).unwrap();
        (
            panel.rect,
            panel.header,
            panel.body,
            a.icon,
            b.icon,
            b.item.cell,
        )
    };
    let shared = center(
        a_icon
            .intersection(b_icon)
            .ok_or("test icons do not overlap")?,
    );
    let padding = Point {
        x: (a_icon.right + b_icon.right) / 2,
        y: shared.y,
    };
    assert!(body.contains(shared) && body.contains(padding));
    assert!(!a_icon.contains(padding) && b_icon.contains(padding));
    let points = [
        Point {
            x: body.left + 29,
            y: body.bottom - 25,
        },
        Point {
            x: (body.left + body.right) / 2,
            y: body.bottom - 25,
        },
        Point {
            x: body.right - 29,
            y: body.bottom - 25,
        },
    ];
    assert_eq!(
        points.map(wallpaper).map(|rgb| rgb[0] >= 210),
        [true, false, false]
    );
    assert!(wallpaper(points[1])[1] < 40 && wallpaper(points[2])[1] > 120);
    let mut samples = serde_json::Map::new();
    for (tag, background) in [
        ("transparent", BoxBackground::Transparent),
        ("translucent", BoxBackground::Translucent),
        ("opaque", BoxBackground::Opaque),
    ] {
        probe
            .state
            .model
            .borrow_mut()
            .commit_organizer(Command::SetBoxBackground { id, background })?;
        let raw = actual_frame(&probe)?;
        write_composite(&out, &format!("{tag}-on-wallpaper.bmp"), &raw)?;
        let alphas = points.map(|p| raw[index(p)].to_le_bytes()[3]);
        assert!(
            match background {
                BoxBackground::Transparent => points
                    .into_iter()
                    .all(|p| raw[index(p)] == baseline[index(p)]),
                BoxBackground::Translucent => alphas.into_iter().all(|a| (1..255).contains(&a)),
                BoxBackground::Opaque => alphas == [255; 3],
            },
            "Unexpected body alpha {alphas:?} for {tag}"
        );
        let composed = points.map(|p| composite(raw[index(p)], wallpaper(p)).to_le_bytes());
        let upper = raw[index(shared)].to_le_bytes();
        let lower = raw[index(padding)].to_le_bytes();
        assert!(
            upper[0] >= 215 && upper[1] <= 110 && upper[2] <= 160,
            "overlap should be upper A: {upper:?}"
        );
        if background == BoxBackground::Transparent {
            assert!(points.iter().zip(composed).all(|(&p, px)| px == composite(baseline[index(p)],wallpaper(p)).to_le_bytes()));
            assert!(
                lower[0] <= 150 && lower[1] >= 85 && lower[2] >= 210,
                "no actual lower B at a transparent padding pixel: {lower:?}"
            );
        }
        if background == BoxBackground::Opaque {
            assert!(composed.windows(2).all(|pair| pair[0] == pair[1]));
            assert!(
                lower[2] < 90 && lower[3] == 255,
                "opaque body let through B artwork: {lower:?}"
            );
        }
        assert!((header.top..header.bottom).any(|y| (header.left..header.right)
            .any(|x| raw[index(Point { x, y })] >> 24 != 0)));
        // Preserve the original premultiplied alpha raster as data; the BMP
        // written above is the inspectable composite on the fixture wallpaper.
        if background == BoxBackground::Transparent {
            let rgba = raw
                .iter()
                .flat_map(|pixel| pixel.to_le_bytes())
                .collect::<Vec<_>>();
            fs::write(out.join("production-alpha.rgba"), rgba)?;
        }
        samples.insert(
            tag.into(),
            json!({"body_alpha": alphas, "composite_rgba": composed, "shared_upper_rgba": upper, "visible_lower_at_padding_rgba": lower}),
        );
    }
    probe
        .state
        .model
        .borrow_mut()
        .commit_organizer(Command::SetBoxBackground {
            id,
            background: BoxBackground::Transparent,
        })?;
    let collision = probe.state.model.borrow().inspect();
    let a = fixture_row(&collision, a_render);
    let b = fixture_row(&collision, b_id);
    assert_eq!(a["label_visible"], true);
    assert_eq!(b["label_visible"], false);
    assert_eq!(b["hit_label"][0], b["hit_label"][2]);
    assert_eq!(b["hit_label"][1], b["hit_label"][3]);
    probe
        .state
        .model
        .borrow_mut()
        .commit_organizer(Command::SetBoxBounds {
            id,
            bounds: Bounds {
                x: 12,
                y: 95,
                width: 355,
                height: 315,
            },
        })?;
    let separated = actual_frame(&probe)?;
    let after = probe.state.model.borrow().inspect();
    let after_b = fixture_row(&after, b_id);
    assert_eq!(
        organizer_row(&after, &b["organizer_id"]),
        organizer_row(&collision, &b["organizer_id"]),
        "Moving the box may only restore B's view, never update its layout or source"
    );
    assert_eq!(after_b["cell"], b["cell"]);
    assert_eq!(after_b["icon"], b["icon"]);
    assert_eq!(after_b["source"], b["source"]);
    assert_eq!(after_b["label_visible"], true);
    assert!(
        probe
            .state
            .model
            .borrow()
            .visuals
            .iter()
            .find(|v| v.item.id == b_id)
            .is_some_and(|v| v.item.cell == b_before)
    );
    let label = &after_b["label"];
    let coord = |i: usize| label[i].as_i64().unwrap() as i32;
    let mut label_ink = 0;
    for y in coord(1)..coord(3) {
        for x in coord(0)..coord(2) {
            let [r, g, b, a] = separated[index(Point { x, y })].to_le_bytes();
            label_ink += usize::from(r > 170 && g > 170 && b > 170 && a > 170);
        }
    }
    assert!(
        label_ink > 20,
        "B label did not visibly reappear after moving only the box"
    );
    write_composite(&out, "box-moved-restore-label-on-wallpaper.bmp", &separated)?;
    assert!(save.is_file());
    fs::write(
        out.join("result.json"),
        serde_json::to_vec_pretty(&json!({
            "route":"production tray menu → command mapping → posted controller message → owned window creates from zero boxes",
            "same_input_desktop":false,"registered_a_tray_icon":false,"tray_rows":rows,
            "former_plus_before_box_alpha":baseline[index(old_plus)].to_le_bytes()[3],
            "actual_layer_premultiplied_dib":true,"wallpaper_is_fixture_composite":true,
        "raster_size":[FRAME.right,FRAME.bottom],"raster_format":"top-down premultiplied RGBA8",
        "label_collision":{"upper_visible":true,"loose_suppressed":true,"loose_label_restored":true,
            "loose_label_ink_pixels_after_moving_only_box":label_ink},
        "box_rect":[panel.left,panel.top,panel.right,panel.bottom],"points":points.map(|p|[p.x,p.y]),
        "icon_overlap":[shared.x,shared.y],"upper_padding_lower_artwork":[padding.x,padding.y],
            "wallpapers":points.map(wallpaper),"modes":samples,"loose_b_pose_preserved":true,
        }))?,
    )?;
    println!(
        "Box Layers production tray and DIB evidence: {}",
        out.display()
    );
    Ok(())
}
