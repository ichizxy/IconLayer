//! The OS chooses the overlay for the actual generated shortcut. Do not
//! request SHGFI_LINKOVERLAY or draw a substitute glyph. Compare only
//! pixels that demonstrably change when the system adds that overlay.
use super::*;
use windows::{
    Win32::{
        Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
        UI::{
            Controls::{IImageList, ILD_TRANSPARENT},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::HSTRING,
};

fn native(source: &std::ffi::OsStr, px: i32, color: u32) -> AppResult<Option<(u32, Image, Image)>> {
    let mut info = SHFILEINFOW::default();
    let list = unsafe {
        SHGetFileInfoW(
            &HSTRING::from(source),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX | SHGFI_ICON | SHGFI_ADDOVERLAYS | SHGFI_OVERLAYINDEX,
        )
    };
    if !info.hIcon.is_invalid() {
        unsafe { DestroyIcon(info.hIcon) }.map_err(error)?;
    }
    if list == 0 || info.hIcon.is_invalid() {
        return Err("系统未提供图像列表".into());
    }
    let slot = (info.iIcon as u32) >> 24;
    if slot == 0 {
        return Ok(None);
    }
    if slot > 15 {
        return Err("系统叠加槽数据无效".into());
    }
    let index = info.iIcon & 0x00ff_ffff;
    let icons: IImageList = unsafe { SHGetImageList(SHIL_EXTRALARGE as i32) }.map_err(error)?;
    let draw = |overlay: u32| {
        let mut dib = Dib::new(px, px)?;
        dib.pixels().fill(color);
        let icon =
            unsafe { icons.GetIcon(index, ILD_TRANSPARENT.0 | (overlay << 8)) }.map_err(error)?;
        let result = unsafe { DrawIconEx(dib.dc, 0, 0, icon, px, px, 0, None, DI_NORMAL) };
        unsafe { DestroyIcon(icon) }.map_err(error)?;
        result.map_err(error)?;
        Ok::<_, String>(dib.image())
    };
    Ok(Some((slot, draw(0)?, draw(slot)?)))
}

fn diff(a: u32, b: u32) -> u32 {
    [0, 8, 16]
        .into_iter()
        .map(|s| ((a >> s) & 255u32).abs_diff((b >> s) & 255))
        .sum()
}

#[derive(Default)]
struct Coverage {
    slot: u32,
    changed: usize,
    matched: usize,
    identical: usize,
}

fn assess(report: &mut Report, case: &str, name: &str, measured: AppResult<Coverage>) {
    let Ok(Coverage {
        slot,
        changed,
        matched,
        identical,
    }) = measured
    else {
        report.check(
            case,
            "Shell overlay reference",
            "query_or_draw_error".into(),
            name,
            false,
            "native_overlay_query_failed",
        );
        return;
    };
    let applicable = (1..=15).contains(&slot) && changed >= 16;
    report.check(
        case,
        "native slot; >=16 marked pixels at sum RGB delta >=96; >=70% closer to marked",
        format!("slot={slot} changed={changed} matched={matched} identical_to_target={identical}"),
        name,
        applicable && 100 * matched >= 70 * changed,
        if applicable {
            "missing_or_wrong_shell_overlay"
        } else {
            NEEDS_OVERLAY
        },
    );
}

pub(super) fn inspect(
    report: &mut Report,
    link: &Item,
    target: Image,
    own: Image,
    color: u32,
) -> AppResult<()> {
    let px = own.w;
    let case = format!("shortcut-{px}px");
    // The negative control removes only the reference capability, not the
    // product glyph or the other 68 checks. No changes to system settings.
    let reference = if report.simulate_no_overlay {
        Ok(None)
    } else {
        native(&link.source, px, color)
    };
    let name = format!("shortcut-{px}.png");
    let (slot, plain, marked) = match reference {
        Ok(Some(reference)) => reference,
        unavailable => {
            report.save(&name, &row(&[own, target]))?;
            assess(
                report,
                &case,
                &name,
                unavailable.map(|_| Coverage::default()),
            );
            return Ok(());
        }
    };
    let mut counts = Coverage {
        slot,
        ..Default::default()
    };
    for (((&a, &b), &c), &t) in plain
        .data
        .iter()
        .zip(&marked.data)
        .zip(&own.data)
        .zip(&target.data)
    {
        if diff(a, b) >= 96 {
            counts.changed += 1;
            counts.matched += usize::from(diff(b, c) < diff(a, c));
            counts.identical += usize::from(diff(c, t) == 0);
        }
    }
    report.save(&name, &row(&[plain, marked, own, target]))?;
    assess(report, &case, &name, Ok(counts));
    Ok(())
}

#[test]
fn capability_loss_never_hides_an_overlay_failure() {
    let mut report = Report::default();
    let sample = |slot, changed, matched| {
        Ok(Coverage {
            slot,
            changed,
            matched,
            identical: 0,
        })
    };
    assess(&mut report, "exact-threshold", "", sample(2, 20, 14));
    assert!(report.result().is_ok());
    assess(&mut report, "invisible", "", sample(2, 15, 15));
    assert_eq!(report.result().unwrap_err(), NEEDS_OVERLAY);
    assess(&mut report, "wrong-glyph", "", sample(2, 20, 13));
    assess(&mut report, "no-slot", "", sample(0, 0, 0));
    assert_eq!(report.failed, 1);
    assert_ne!(report.result().unwrap_err(), NEEDS_OVERLAY);
    let mut query = Report::default();
    assess(&mut query, "query", "", Err("simulated".into()));
    assert_eq!(query.failed, 1);
    assert!(query.blocked.is_none());
}
