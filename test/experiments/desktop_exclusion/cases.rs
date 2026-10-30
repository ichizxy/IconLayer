use super::{
    Result, capture,
    host::{Host, Pidl, pump},
    suppression::{FENCE, Hook},
};
use serde_json::{Value, json};
use std::path::Path;
use windows::Win32::{
    Foundation::*,
    UI::{Controls::*, Shell::*, WindowsAndMessaging::*},
};

fn count(host: &Host) -> Result<i32> {
    Ok(unsafe { host.view.ItemCount(SVGIO_ALLVIEW)? })
}
fn point(host: &Host, pidl: &Pidl) -> Result<Value> {
    let p = unsafe { host.view.GetItemPosition(pidl.0)? };
    Ok(json!([p.x, p.y]))
}
fn selected(host: &Host, pidl: &Pidl) -> Result<bool> {
    let index = host.index(pidl)?;
    Ok(unsafe {
        SendMessageW(
            host.list,
            LVM_GETITEMSTATE,
            Some(WPARAM(index as usize)),
            Some(LPARAM(LVIS_SELECTED.0 as isize)),
        )
    }
    .0 != 0)
}
fn hit(host: &Host, p: POINT) -> i32 {
    let mut ht = LVHITTESTINFO {
        pt: p,
        ..Default::default()
    };
    unsafe {
        SendMessageW(
            host.list,
            LVM_HITTEST,
            None,
            Some(LPARAM(&mut ht as *mut _ as isize)),
        )
    }
    .0 as i32
}

pub fn run(mode: &str, fixture: &Path, output: &Path) -> Result<Value> {
    let host = Host::new(fixture)?;
    let target = host.target()?;
    // Reproducible native positions; other items remain well outside the target region.
    unsafe {
        for i in 0..count(&host)? {
            let pidl = Pidl(host.view.Item(i)?);
            host.position(
                &pidl,
                POINT {
                    x: 30 + i * 170,
                    y: 30,
                },
            )?;
        }
    }
    match mode {
        "remove" => remove(&host, &target),
        "suppress" => suppress(&host, &target, output),
        "parking" => parking(&host, &target, output),
        "native_fence" => fence(&host, &target, output),
        _ => Err("Unknown experiment".into()),
    }
}

fn remove(host: &Host, target: &Pidl) -> Result<Value> {
    let mut attempts = Vec::new();
    // No cross-process pointers: both PIDL and DefView are in this process.
    for (name, window) in [
        ("DefView", host.window),
        ("ExplorerBrowser parent", host.parent),
    ] {
        let before = count(host)?;
        let result = unsafe {
            SHShellFolderView_Message(window, SFVM_REMOVEOBJECT, LPARAM(target.0 as isize))
        }
        .0;
        pump(100);
        let after = count(host)?;
        let target_remains = host.index(target).is_ok();
        let selection = host.select_all()?;
        host.clear_selection()?;
        let refresh = host.refresh();
        attempts.push(json!({"window":name, "return_value":result,"before":before,"after":after,
            "target_remains":target_remains,"selected_count_after_remove":selection,
            "refresh_result": format!("{refresh:?}"), "after_refresh":count(host)?,
            "target_after_refresh":host.index(target).is_ok(), "effective_removal":after == before - 1 && !target_remains}));
    }
    Ok(
        json!({"case":"remove", "attempts":attempts,"scope":"same-process actual Shell DefView; existing Explorer not tested"}),
    )
}

fn suppress(host: &Host, target: &Pidl, output: &Path) -> Result<Value> {
    let index = host.index(target)?;
    let target_rect = capture::rect(host.list, index)?;
    let other_rect = capture::rect(host.list, (index + 1) % 3)?;
    let hook = Hook::install(host.window, host.list, index)?;
    let before = capture::print(host.list, &output.join("suppress-before.bmp"))?;
    hook.state.hide.set(true);
    let after = capture::print(host.list, &output.join("suppress-hidden.bmp"))?;
    if before.colors(target_rect) < 4 || before.colors(other_rect) < 4 {
        return Err("Native baseline did not render both fixture icons".into());
    }
    let draw_only_selection = host.select_all()?;
    let draw_only_selected_hidden = selected(host, target)?;
    host.clear_selection()?;
    hook.state.gate.set(true);
    let gated_selection = host.select_all()?;
    let gated_hidden = selected(host, target)?;
    host.clear_selection()?;
    let center = POINT {
        x: (target_rect.left + target_rect.right) / 2,
        y: target_rect.top + 12,
    };
    let blocked_before = hook.state.blocked.get();
    unsafe {
        SendMessageW(
            host.list,
            WM_LBUTTONDOWN,
            Some(WPARAM(1)),
            Some(LPARAM(((center.y as u32) << 16 | center.x as u32) as isize)),
        );
    }
    let mouse_intercepted = hook.state.blocked.get() > blocked_before;
    let hidden_hit_test = hit(host, center);
    let refresh = host.refresh();
    // Re-resolve identity after rebuild; indexes are not stable identities.
    hook.state.index.set(host.index(target)?);
    let refreshed = capture::print(host.list, &output.join("suppress-refreshed.bmp"))?;
    let refreshed_rect = capture::rect(host.list, host.index(target)?)?;
    let selection_after_refresh = host.select_all()?;
    let selected_after_refresh = selected(host, target)?;
    host.clear_selection()?;
    let stats = json!({"paint_skips":hook.state.skipped.get(),"selection_notifications":hook.state.notified.get(),"blocked":hook.state.blocked.get()});
    drop(hook);
    let restored = capture::print(host.list, &output.join("suppress-restored.bmp"))?;
    Ok(
        json!({"case":"suppress", "method":"NM_CUSTOMDRAW skip in own DefView + mouse/selection notification gates; not Windhawk GDI injection",
        "target_changed_pixels":before.different(&after,target_rect),"other_changed_pixels":before.different(&after,other_rect),
        "target_colors_before":before.colors(target_rect),"target_colors_hidden":after.colors(target_rect),
        "view_member_count":count(host)?,"draw_only_selected_count":draw_only_selection,"draw_only_hidden_selected":draw_only_selected_hidden,
        "gated_selected_count":gated_selection,"gated_hidden_selected":gated_hidden,"mouse_intercepted":mouse_intercepted,
        "raw_hit_test_still_finds_hidden":hidden_hit_test == index,"refresh_result":format!("{refresh:?}"),
        "refreshed_hidden_colors":refreshed.colors(refreshed_rect),"selected_count_after_refresh":selection_after_refresh,
        "hidden_selected_after_refresh":selected_after_refresh,"restored_target_colors":restored.colors(refreshed_rect),"callbacks":stats,
        "unverified":["Explorer injection", "physical Ctrl+A/keyboard/marquee/OLE", "UI Automation/accessibility", "Windows update compatibility"]}),
    )
}

fn parking(host: &Host, target: &Pidl, output: &Path) -> Result<Value> {
    let original = unsafe { host.view.GetItemPosition(target.0)? };
    let old_rect = capture::rect(host.list, host.index(target)?)?;
    let before = capture::print(host.list, &output.join("parking-before.bmp"))?;
    let move_result = host.position(
        target,
        POINT {
            x: -10000,
            y: -10000,
        },
    );
    let parked = point(host, target)?;
    let after = capture::print(host.list, &output.join("parking-after.bmp"))?;
    let selected_count = host.select_all()?;
    let hidden_selected = selected(host, target)?;
    host.clear_selection()?;
    host.refresh()?;
    let after_refresh = point(host, target)?;
    unsafe {
        host.view
            .SetCurrentFolderFlags(FWF_AUTOARRANGE.0 as u32, FWF_AUTOARRANGE.0 as u32)?;
    }
    pump(100);
    let autoarrange = point(host, target)?;
    unsafe {
        host.view
            .SetCurrentFolderFlags(FWF_AUTOARRANGE.0 as u32, 0)?;
    }
    host.position(target, original)?;
    Ok(
        json!({"case":"parking","move_result":format!("{move_result:?}"),"original":[original.x,original.y],
        "parked":parked,"original_region_changed_pixels":before.different(&after,old_rect),
        "old_region_colors_after":after.colors(old_rect),"view_member_count":count(host)?,
        "selected_count":selected_count,"hidden_selected":hidden_selected,"after_refresh":after_refresh,
        "after_autoarrange":autoarrange,"restored":point(host,target)?,
        "scope":"own native view coordinate experiment; no real multi-monitor or Explorer crash restoration"}),
    )
}

fn fence(host: &Host, target: &Pidl, output: &Path) -> Result<Value> {
    let original = unsafe { host.view.GetItemPosition(target.0)? };
    // Put the other native items outside the fence, including their labels.
    let mut row = 0;
    unsafe {
        for i in 0..count(host)? {
            if i != host.index(target)? {
                let pidl = Pidl(host.view.Item(i)?);
                host.position(
                    &pidl,
                    POINT {
                        x: 20,
                        y: 20 + row * 140,
                    },
                )?;
                row += 1;
            }
        }
    }
    let hook = Hook::install(host.window, host.list, host.index(target)?)?;
    host.position(target, POINT { x: 250, y: 140 })?;
    let bounds = capture::rect(host.list, host.index(target)?)?;
    let baseline = capture::print(host.list, &output.join("native-fence-before.bmp"))?;
    hook.state.fence.set(true);
    let picture = capture::print(host.list, &output.join("native-fence.bmp"))?;
    let inside = bounds.left >= FENCE.left
        && bounds.top >= FENCE.top
        && bounds.right <= FENCE.right
        && bounds.bottom <= FENCE.bottom;
    let native_hit = hit(
        host,
        POINT {
            x: (bounds.left + bounds.right) / 2,
            y: bounds.top + 12,
        },
    );
    let selected_count = host.select_all()?;
    host.clear_selection()?;
    host.refresh()?;
    let after_refresh = point(host, target)?;
    host.position(target, original)?;
    // Sample empty background, not text/shadows from a neighboring native item.
    let background_pixel = picture.pixels[(260 * picture.width + 380) as usize] & 0xffffff;
    Ok(
        json!({"case":"native_fence","native_items":count(host)?,"duplicate_added":false,
        "target_bounds_inside_fence":inside,"native_hit_matches_target":native_hit == host.index(target)?,
        "native_icon_colors":picture.colors(bounds),"background_pixel_rgb":background_pixel,
        "fence_background_printed": background_pixel == 0x305070,
        "fence_changed_pixels": baseline.different(&picture, FENCE),
        "selected_count":selected_count,"after_refresh":after_refresh,"restored":point(host,target)?,
        "scope":"background painted in own Shell custom-draw callback with original native item; no separate production overlay",
        "unverified":["real wallpaper/DWM stacking", "collapse/scroll/paging", "overlapping boxes", "multi-monitor DPI"]}),
    )
}
