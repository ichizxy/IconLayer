//! Opt in to local Shell resources; neither test invokes a verb or changes
//! desktop settings. Only the second reads actual occupancy and geometry.
use super::*;
use crate::{
    model::{Desktop, Rect, Screen},
    pixels::over,
    render::{Background, Canvas},
};

fn bin() -> Bound {
    Bound::item(PARSING.clone(), None)
}

fn settle(images: &mut Images, sizes: &[i32]) -> AppResult<()> {
    let start = Instant::now();
    loop {
        images.poll();
        for &px in sizes {
            images.get(0, px);
        }
        let watch = images.bin.as_ref().unwrap();
        if !watch.pending && !watch.retry && images.schedule.pending().is_empty() {
            for &px in sizes {
                assert_eq!(images.kind(0, px), Some(Kind::Icon));
                let art = images.peek(0, px);
                assert_eq!((art.w, art.h), (px, px));
            }
            return Ok(());
        }
        if start.elapsed() >= Duration::from_secs(5) {
            return Err("图像线程超时".into());
        }
        thread::sleep(Duration::from_millis(2));
    }
}

fn expected(full: bool, px: i32) -> Image {
    let user = configured(HKEY_CURRENT_USER, full, px);
    let class = configured(HKEY_CLASSES_ROOT, full, px);
    let stock = stock(full, px).unwrap();
    let source = if user.is_some() {
        "explorer"
    } else if class.is_some() {
        "class"
    } else {
        "stock"
    };
    let image = user.or(class).unwrap_or_else(|| stock.clone());
    println!(
        "px={px} occupied={full} source={source} stock_match={}",
        image.data == stock.data
    );
    image
}

fn contact_sheet(px: i32, frames: &[Image]) -> AppResult<()> {
    let Some(dir) = std::env::var_os("ICON_LAYER_BIN_ART_DIR") else {
        return Ok(());
    };
    let side = px + 16;
    let mut sheet = Image {
        w: side * frames.len() as i32,
        h: side,
        data: vec![0xff235478; (side * side) as usize * frames.len()],
    };
    for (i, frame) in frames.iter().enumerate() {
        for (y, row) in frame.data.chunks(px as usize).enumerate() {
            let start = (8 + y) * sheet.w as usize + i * side as usize + 8;
            for (dst, &src) in sheet.data[start..].iter_mut().zip(row) {
                *dst = over(*dst, src);
            }
        }
    }
    let path = std::path::Path::new(&dir).join(format!("bin-{px}.png"));
    sheet.write(std::fs::File::create_new(path).map_err(|e| e.to_string())?)
}

#[test]
#[ignore = "use actual local Windows icon resources on an isolated canvas"]
fn controlled_bin_art() -> AppResult<()> {
    let _com = Apartment::enter()?;
    let (send, state) = mpsc::channel();
    let mut images = Images::with_previews(
        vec![bin()],
        |_| true,
        move || state.try_recv().expect("unexpected occupancy scan"),
    )?;
    send.send(Some(false)).unwrap();
    images.watch_bin(true);
    let sizes = [48, 74, 96, 144];
    let mut scenes = Vec::new();
    for px in sizes {
        let bounds = Rect {
            right: 512,
            bottom: 512,
            ..Default::default()
        };
        let dpi = (2 * px) as u32;
        let desktop = Desktop::new(vec![Screen {
            id: "isolated".into(),
            work: bounds,
            physical_dpi: dpi,
            dpi,
            line_px: px / 3,
            labels: vec![vec!["Bin".into()]],
            checkboxes: false,
        }])?;
        let canvas = Canvas::new(bounds, Background::Transparent)?;
        assert_eq!(desktop.icon_frame(0).image_size, px);
        scenes.push((desktop, canvas, Vec::new()));
        images.get(0, px);
    }
    assert!(
        images.schedule.pending().is_empty(),
        "art requested before first sample"
    );
    for (step, full) in [false, true, false].into_iter().enumerate() {
        if step != 0 {
            send.send(Some(full)).unwrap();
            // Trigger the real review timer path without sleeping for 2.5 s.
            images.bin.as_mut().unwrap().next = Some(Instant::now());
        }
        settle(&mut images, &sizes)?;
        assert_eq!(images.serial, sizes.len() as u64 * (step as u64 + 1));
        for (desktop, canvas, frames) in &mut scenes {
            let frame = desktop.icon_frame(0);
            let px = frame.image_size;
            let art = expected(full, px);
            assert!(art.data == images.peek(0, px).data);
            assert!(art.data.contains(&0));
            assert!(art.data.iter().any(|&p| p >> 24 == 255));
            assert!(art.data.iter().all(|&p| {
                let [a, r, g, b] = p.to_be_bytes();
                r <= a && g <= a && b <= a
            }));
            canvas.draw(desktop, &mut images, false)?;
            let r = frame.icon;
            let stride = canvas.dib.w;
            let pixels = canvas.dib.pixels();
            let mut data = Vec::new();
            for y in r.top..r.bottom {
                let start = (y * stride + r.left) as usize;
                data.extend_from_slice(&pixels[start..start + px as usize]);
            }
            assert!(
                data.iter()
                    .copied()
                    .eq(art.data.iter().map(|&p| over(0x01000000, p)))
            );
            frames.push(Image { w: px, h: px, data });
        }
        for sample in [Some(full), None] {
            send.send(sample).unwrap();
            images.rescan_bin(false);
            settle(&mut images, &sizes)?;
            assert_eq!(images.serial, sizes.len() as u64 * (step as u64 + 1));
        }
    }
    for (px, (_, _, frames)) in sizes.into_iter().zip(scenes) {
        let changed = frames[0]
            .data
            .iter()
            .zip(&frames[1].data)
            .filter(|(a, b)| a != b)
            .count();
        println!(
            "px={px} empty->full changed={changed} of {} full->empty restored={}",
            px * px,
            frames[0].data == frames[2].data
        );
        assert!(changed > 0 && frames[0].data == frames[2].data);
        assert!(stock(false, px).unwrap().data != stock(true, px).unwrap().data);
        contact_sheet(px, &frames)?;
    }
    Ok(())
}

#[test]
#[ignore = "read-only live occupancy and Explorer geometry, explicit opt-in only"]
fn inspect_live_bin_art() -> AppResult<()> {
    use windows::Win32::UI::HiDpi::*;
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
        .map_err(|e| e.to_string())?;
    let _com = Apartment::enter()?;
    let layout = native::read()?;
    let px = layout.icon;
    let pos = layout
        .items
        .into_iter()
        .find(|p| p.parsing.eq_ignore_ascii_case(&*PARSING))
        .ok_or("桌面中没有回收站图标")?
        .point;
    println!(
        "bin_rect=[{},{},{},{}] px={px}",
        pos.x,
        pos.y,
        pos.x + px,
        pos.y + px
    );
    let full = occupied().ok_or("无法确认回收站状态")?;
    let expected = expected(full, px);
    for review in [false, true] {
        let mut images = if review {
            Images::review(vec![bin()], true)?
        } else {
            Images::bound(vec![bin()], true)?
        };
        images.watch_bin(review);
        settle(&mut images, &[px])?;
        assert_eq!(images.bin.as_ref().unwrap().occupied, Some(full));
        assert!(images.peek(0, px).data == expected.data);
        println!("review={review} occupied={full} matches=true");
    }
    assert_eq!(occupied(), Some(full));
    Ok(())
}
