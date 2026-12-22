//! Direct callbacks on a private STA. The application target, source payload
//! and the opposite Shell folder are real; no global drag, input or clipboard.
use super::*;
use crate::{Item, model::Mods, window::Window as Preview};

fn preview(entries: &[&Path]) -> AppResult<Preview> {
    let items = entries
        .iter()
        .map(|path| Item {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            source: path.as_os_str().to_owned(),
        })
        .collect();
    Preview::new(items, false)
}

fn icon(app: &Preview, index: usize) -> Point {
    let r = app.state.borrow().desktop.icon_frame(index).icon;
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn send(
    target: &IDropTarget,
    pt: POINTL,
    data: &IDataObject,
    source: Option<&IDropSource>,
    keys: MODIFIERKEYS_FLAGS,
    expected: DROPEFFECT,
) -> AppResult<()> {
    unsafe {
        let mut effect = EFFECTS;
        target
            .DragEnter(data, keys | MK_LBUTTON, pt, &mut effect)
            .map_err(shell::error)?;
        require!(effect == expected);
        effect = EFFECTS;
        target
            .DragOver(keys | MK_LBUTTON, pt, &mut effect)
            .map_err(shell::error)?;
        require!(effect == expected);
        if let Some(source) = source {
            require!(source.QueryContinueDrag(false, keys) == DRAGDROP_S_DROP);
        }
        // Optimized moves can return NONE. Verify the files, never delete
        // based on the effect or assume the source needs to finish a move.
        effect = EFFECTS;
        target
            .Drop(data, keys, pt, &mut effect)
            .map_err(shell::error)?;
        println!("negotiated={} returned={}", expected.0, effect.0);
    }
    Ok(())
}

// Shell helpers may outlive this STA; only the private process launcher
// owns the desktop and closes it after the worker has exited.
pub(crate) fn desktop_folder_round_trip() -> AppResult<()> {
    require!(crate::session::isolated());
    let root = fixture::fresh_dir("motion-transfer")?;
    let _root = snapshot::Bound::directory(&root)?.lock_directory()?;
    println!("Evidence: {}", fixture::evidence(&root));
    let desktop = folder(&root, "desktop")?;
    let inside = folder(&desktop, "inside")?;
    let outside = folder(&root, "outside")?;
    let incoming = root.join("外部.txt");
    let outgoing = desktop.join("桌面.txt");
    fs::write(&incoming, b"in").map_err(io)?;
    fs::write(&outgoing, b"out").map_err(io)?;
    let source = incoming.clone().into_os_string();
    let names = std::slice::from_ref(&source);
    {
        let app = preview(&[&outside])?;
        let dest = icon(&app, 0);
        require!(app.state.hit(dest, false) == Hit::Reject);
        app.check_incoming(&outside, names, dest, || {
            require!(app.state.borrow().desktop.icon_frame(0).hot);
            Ok(())
        })?;
        require!(app.state.hit(dest, false) == Hit::Reject);
        require!(fs::read(outside.join("外部.txt")).map_err(io)? == b"in");
        require!(fs::read(&incoming).map_err(io)? == b"in");
        app.check_error()?;
    }
    let app = preview(&[&outgoing, &inside])?;
    let blank = {
        let s = app.state.borrow();
        s.desktop
            .grid_centers()
            .find(|&p| s.desktop.hit(p).is_none())
            .ok_or("无空白格")?
    };
    let target = &app.controller.0.target;
    let pt = screen(app.hwnd, blank)?;
    let other = shell::data_object(names, app.hwnd)?;
    require!(app.state.hit(blank, false) == Hit::Reject);
    app.check_blank(&incoming, || {
        send(target, pt, &other, None, NONE, DROPEFFECT_MOVE)
    })?;
    require!(app.state.hit(blank, false) == Hit::Reject);
    require!(app.state.borrow().rescan_pending());
    eventually(|| desktop.join("外部.txt").is_file() && !incoming.exists())?;
    require!(fs::read(desktop.join("外部.txt")).map_err(io)? == b"in");
    println!("PASS incoming: CF_HDROP to folder (Ctrl), Shell to desktop (default move)");

    let item = outgoing.clone().into_os_string();
    let start = icon(&app, 0);
    let dest = icon(&app, 1);
    let begin = || -> AppResult<source::Drag> {
        let at = Point {
            x: start.x + 5,
            y: start.y + 3,
        };
        {
            let mut s = app.state.borrow_mut();
            s.desktop.down(at, Mods::default());
            s.desktop.move_to(blank);
        }
        let (bitmap, grip) = app.state.drag_image().ok_or("缺少拖影")?;
        require!(grip.x == bitmap.w / 2 + 5 && grip.y == bitmap.h / 2 + 3);
        app.controller.prepare(std::slice::from_ref(&item), false)
    };
    let drag = begin()?;
    let point = screen(app.hwnd, dest)?;
    unsafe {
        let mut effect = drag.allowed;
        target
            .DragEnter(&drag.data, MK_LBUTTON, point, &mut effect)
            .map_err(shell::error)?;
        require!(effect == DROPEFFECT_MOVE);
        require!(app.state.borrow().desktop.frames().iter().all(|f| !f.ghost));
        require!(drag.source.QueryContinueDrag(true, MK_LBUTTON) == DRAGDROP_S_CANCEL);
        target.DragLeave().map_err(shell::error)?;
    }
    drop(drag);
    require!(outgoing.is_file() && !inside.join("桌面.txt").exists());

    let drag = begin()?;
    let external = shell::drop_target(outside.as_os_str(), app.hwnd)?;
    send(
        &external,
        pt,
        &drag.data,
        Some(&drag.source),
        MK_CONTROL,
        DROPEFFECT_COPY,
    )?;
    drop(drag);
    eventually(|| outside.join("桌面.txt").is_file())?;
    require!(fs::read(outside.join("桌面.txt")).map_err(io)? == b"out" && outgoing.is_file());
    let drag = begin()?;
    send(
        target,
        point,
        &drag.data,
        Some(&drag.source),
        NONE,
        DROPEFFECT_MOVE,
    )?;
    drop(drag);
    app.state.borrow_mut().desktop.cancel();
    eventually(|| inside.join("桌面.txt").is_file() && !outgoing.exists())?;
    require!(fs::read(inside.join("桌面.txt")).map_err(io)? == b"out");
    require!(!app.controller.active());
    println!("PASS outgoing: Esc, external folder (Ctrl), local folder (default move)");
    app.check_error()?;
    drop(app);

    // Reuse the same multi-item modifier cases as --check-drag-drop.
    let modifiers = folder(&root, "modifiers")?;
    let paths = [
        modifiers.join("first.txt").into_os_string(),
        modifiers.join("second.txt").into_os_string(),
    ];
    fs::write(&paths[0], b"first").map_err(io)?;
    fs::write(&paths[1], b"second").map_err(io)?;
    let mut log = File::create_new(root.join("checks.tsv")).map_err(io)?;
    transfers(&Probe::new()?, &modifiers, &paths, &mut log)
}
