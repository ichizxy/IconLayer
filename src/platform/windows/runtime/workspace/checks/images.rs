//! Only this test workspace and its program-owned normalized resource library.
use super::super::images::READY;
use super::*;
use crate::{
    application::images::RasterImage,
    domain::background::{Background, ImageFit},
};
use std::time::{Duration, Instant};
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion};
fn pump(cell: &RefCell<Manager>, id: GroupId) -> AppResult<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let controller = cell.borrow().controller;
    while cell.borrow().boxes[&id]
        .borrow()
        .app
        .background_image
        .is_none()
        && Instant::now() < deadline
    {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, controller, READY, READY, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    if cell.borrow().boxes[&id]
        .borrow()
        .app
        .background_image
        .is_none()
    {
        Err("图片后台结果未到达实际盒子".into())
    } else {
        Ok(())
    }
}
pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    let saved = cell.borrow().model.clone();
    let result = (|| -> AppResult<()> {
        let ids: Vec<_> = cell.borrow().boxes.keys().take(2).copied().collect();
        if ids.len() < 2 {
            return Err("图片检查需要两个夹具盒子".into());
        }
        let asset = cell.borrow().images.repository.store(&RasterImage {
            width: 2,
            height: 1,
            pixels: vec![0xff204060, 0x80402010],
        })?;
        let mut draft = settings::snapshot(&cell.borrow());
        for item in &mut draft.appearance.boxes {
            if ids.contains(&item.id) {
                let mut style = draft.appearance.global.clone();
                style.background = Some(Background {
                    asset: asset.clone(),
                    fit: ImageFit::Contain,
                    opacity: 128,
                    auto_theme: true,
                });
                item.value = Some(style);
            }
        }
        settings::apply(&mut cell.borrow_mut(), &draft)?;
        pump(cell, ids[0])?;
        let first = cell.borrow().boxes[&ids[0]].clone();
        let second = cell.borrow().boxes[&ids[1]].clone();
        {
            let a = first.borrow();
            let b = second.borrow();
            if !std::sync::Arc::ptr_eq(
                a.app.background_image.as_ref().unwrap(),
                b.app
                    .background_image
                    .as_ref()
                    .ok_or("第二盒没有共享图片")?,
            ) || a.app.appearance.body.color == draft.appearance.global.body.color
                || cell.borrow().image_cache.allocated_bytes() != 8
            {
                return Err("图片未共享缓存、未自动取色或预算错误".into());
            }
        }
        let front = first.borrow().front;
        let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
        if region.is_null() {
            return Err("图片检查无法分配区域".into());
        }
        let correct = {
            let state = first.borrow();
            unsafe {
                let mut correct = GetWindowRgn(front, region) > 0;
                for y in (0..state.view.height(&state.app)).step_by(8) {
                    for x in (0..state.app.layout.rect.width).step_by(8) {
                        correct &= (PtInRegion(region, x, y) != 0)
                            == state.view.interactive(&state.app, x, y);
                    }
                }
                DeleteObject(region);
                correct
            }
        };
        if !correct {
            return Err("图片改变了原生穿透/项目命中区域".into());
        }
        first.borrow_mut().destroy_surfaces();
        cell.borrow_mut().recover();
        if first.borrow().app.background_image.is_none()
            || unsafe { IsWindow(first.borrow().front) } == 0
        {
            return Err("图片在窗口重建后丢失".into());
        }
        let mut draft = settings::snapshot(&cell.borrow());
        for item in &mut draft.appearance.boxes {
            if ids.contains(&item.id) {
                item.value.as_mut().unwrap().background = None;
            }
        }
        settings::apply(&mut cell.borrow_mut(), &draft)?;
        if first.borrow().app.background_image.is_some()
            || second.borrow().app.background_image.is_some()
            || cell.borrow().image_cache.allocated_bytes() != 0
        {
            return Err("移除图片未释放会话和共享资源".into());
        }
        println!("{{\"background_shared_pixels_native_regions_recovery_release\":true}}");
        Ok(())
    })();
    cell.borrow_mut().model = saved;
    cell.borrow_mut().sync_boxes(false)?;
    result
}
