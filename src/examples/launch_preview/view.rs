//! Only read the UIA tree and rendered client area of our one private HWND.
use super::{process::Child, *};
use std::{
    thread,
    time::{Duration, Instant},
};
use ui_core::Design;
use windows::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::{ClientToScreen, HDC},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::{
            Accessibility::*,
            Input::KeyboardAndMouse::{VK_END, VK_HOME},
            WindowsAndMessaging::*,
        },
    },
    core::BOOL,
};

// windows-rs gates this user32 function behind the unrelated XPS feature.
#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(hwnd: HWND, dc: HDC, flags: u32) -> BOOL;
}

#[derive(PartialEq, Eq)]
pub(super) struct View {
    // Relative to client origin: window positions can change between runs.
    pub(super) boxes: Vec<[i32; 4]>,
    pub(super) focus: Vec<usize>,
}

pub(super) fn read(
    child: &Child,
    hwnd: HWND,
    mode: Mode,
    selected: Option<usize>,
    log: &mut File,
) -> Test<View> {
    child.verify(hwnd)?;
    unsafe {
        let app: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let root = app.ElementFromHandle(hwnd)?;
        require!(
            root.CurrentProcessId()? as u32 == child.pid
                && root.CurrentControlType()? == UIA_ListControlTypeId
                && root.CurrentName()? == "桌面",
            "unexpected UIA root"
        );
        let filter = app.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &UIA_ListItemControlTypeId.0.into(),
        )?;
        let icons = root.FindAll(TreeScope_Children, &filter)?;
        let count = icons.Length()?;
        require!(
            count as usize == mode.items.len(),
            "unexpected accessible item count"
        );
        let mut origin = POINT::default();
        ClientToScreen(hwnd, &mut origin).ok()?;
        let mut rect = RECT::default();
        GetClientRect(hwnd, &mut rect)?;
        let mut boxes = vec![[0; 4]; mode.items.len()];
        let mut focus = vec![];
        let mut chosen = vec![];
        for i in 0..count {
            let icon = icons.GetElement(i)?;
            require!(
                icon.CurrentProcessId()? as u32 == child.pid,
                "foreign UIA element"
            );
            let name = icon.CurrentName()?.to_string();
            let index = mode
                .items
                .iter()
                .position(|item| *item == name)
                .ok_or("unknown item")?;
            let r = icon.CurrentBoundingRectangle()?;
            let (x, y, w, h) = (
                r.left - origin.x,
                r.top - origin.y,
                r.right - r.left,
                r.bottom - r.top,
            );
            require!(
                boxes[index] == [0; 4]
                    && x >= 0
                    && y >= 0
                    && w > 0
                    && h > 0
                    && x + w <= rect.right
                    && y + h <= rect.bottom,
                "duplicate or clipped item"
            );
            boxes[index] = [x, y, w, h];
            let select: IUIAutomationSelectionItemPattern =
                icon.GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
            if select.CurrentIsSelected()?.as_bool() {
                chosen.push(index)
            }
            if icon.CurrentHasKeyboardFocus()?.as_bool() {
                focus.push(index)
            }
        }
        writeln!(
            log,
            r#"{{"pid":{},"items":{:?},"bounds":{boxes:?},"selected":{chosen:?},"focus":{focus:?}}}"#,
            child.pid, mode.items
        )?;
        require!(
            chosen.as_slice() == selected.as_slice() && (selected.is_none() || focus == chosen),
            "selection or focus mismatch"
        );
        Ok(View { boxes, focus })
    }
}

fn capture(child: &Child, hwnd: HWND, path: &Path, boxes: &[[i32; 4]]) -> Test<Vec<u32>> {
    child.verify(hwnd)?;
    let mut rect = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rect)? }
    let mut dib = pixels::Dib::new(rect.right, rect.bottom)?;
    // Allow asynchronous thumbnails to settle without ever reading a screen DC.
    let mut previous = Vec::new();
    let start = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(160));
        child.verify(hwnd)?;
        unsafe { PrintWindow(hwnd, dib.dc, 1).ok()? } // PW_CLIENTONLY
        let image = dib.image();
        if start.elapsed() > Duration::from_millis(450) && image.data == previous {
            image.write(File::create_new(path)?)?;
            for &[x, y, w, h] in boxes {
                let lit = (y..y + h).any(|row| {
                    let offset = (row * image.w + x) as usize;
                    image.data[offset..offset + w as usize]
                        .iter()
                        .any(|&p| (p & 0x00ffffff) > 0xe0e0e0)
                });
                require!(lit, "empty rendered item");
            }
            return Ok(image.data);
        }
        require!(
            start.elapsed() < Duration::from_secs(8),
            "unstable client image"
        );
        previous = image.data;
    }
}

fn replay(subsystem: Subsystem) -> Vec<(usize, Design)> {
    const _: () = assert!(Design::ALL.len() <= 9);
    // Keep the old comparison order for console builds. Only the GUI
    // contract requires the current first-launch design and full rail.
    let (designs, last): (&[Design], _) = match subsystem {
        Subsystem::Gui => (&Design::ALL, Design::INITIAL),
        Subsystem::Console => (&Design::LEGACY, Design::LEGACY[0]),
    };
    let mut steps: Vec<_> = (1..).zip(designs.iter().copied()).collect();
    let end = designs.iter().position(|&d| d == last).unwrap();
    steps.rotate_left(end + 1);
    steps
}

#[test]
fn replay_uses_picker_keys_and_preserves_legacy_order() {
    let steps = replay(Subsystem::Gui);
    assert_eq!(steps.last().unwrap().1, Design::INITIAL);
    assert_eq!(steps.len(), Design::ALL.len());
    for (i, design) in Design::ALL.into_iter().enumerate() {
        assert!(steps.contains(&(i + 1, design)));
    }
    assert_eq!(
        replay(Subsystem::Console),
        [(2, Design::Deck), (3, Design::Index), (1, Design::Island)]
    );
}

fn verify_selection(child: &Child, hwnd: HWND, expected: Design) -> Test<()> {
    for design in Design::ALL {
        require!(
            child.checked(hwnd, design.label())? == (design == expected),
            "unexpected motion radio selection"
        );
    }
    Ok(())
}

pub(super) fn switch_designs(child: &Child, hwnd: HWND, batch: &Batch, log: &mut File) -> Test<()> {
    if batch.subsystem == Subsystem::Gui {
        verify_selection(child, hwnd, Design::INITIAL)?;
        writeln!(
            log,
            r#"{{"case":"motion","initial":"{}"}}"#,
            Design::INITIAL.id()
        )?;
    }
    let mut frames = Vec::new();
    for (key, design) in replay(batch.subsystem) {
        let code = b'0' as usize + key;
        child.send(hwnd, WM_KEYDOWN, code)?;
        child.send(hwnd, WM_KEYUP, code)?;
        if batch.subsystem == Subsystem::Gui {
            verify_selection(child, hwnd, design)?;
        }
        let picture = format!("motion-{key}.png");
        let frame = capture(child, hwnd, &batch.folder.join(&picture), &[])?;
        writeln!(
            log,
            r#"{{"case":"motion","key":{key},"design":"{}","client":"{picture}"}}"#,
            design.id()
        )?;
        require!(!frames.contains(&frame), "motion designs look identical");
        frames.push(frame);
    }
    Ok(())
}

pub(super) fn exercise(
    child: &Child,
    hwnd: HWND,
    mode: Mode,
    batch: &Path,
    case: &str,
    saved: Option<&View>,
    log: &mut File,
) -> Test<View> {
    let first = read(child, hwnd, mode, None, log)?;
    let picture = format!("{case}.png");
    let before = capture(child, hwnd, &batch.join(&picture), &first.boxes)?;
    writeln!(log, r#"{{"case":"{case}","client":"{picture}"}}"#)?;
    if let Some(previous) = saved {
        require!(
            &first == previous,
            "reload did not restore focus and geometry"
        );
        return Ok(first);
    }
    // Exercise the normal keyboard path, not a file activation. Select a
    // different end of the list in the two modes so focus cannot bleed over.
    let (key, index) = if mode.delta > 0 {
        (VK_HOME, 0)
    } else {
        (VK_END, mode.items.len() - 1)
    };
    child.send(hwnd, WM_KEYDOWN, key.0 as usize)?;
    child.send(hwnd, WM_KEYUP, key.0 as usize)?;
    let selected = read(child, hwnd, mode, Some(index), log)?;
    child.send(
        hwnd,
        WM_MOUSEWHEEL,
        ((mode.delta as u16 as usize) << 16) | 8,
    )?;
    let changed = read(child, hwnd, mode, Some(index), log)?;
    let old = selected.boxes[index][3];
    let new = changed.boxes[index][3];
    require!(
        (new - old).signum() == i32::from(mode.delta.signum()),
        "wheel did not change item height"
    );
    let picture = format!("{case}-selected.png");
    let after = capture(child, hwnd, &batch.join(&picture), &changed.boxes)?;
    require!(before != after, "selection and zoom not rendered");
    writeln!(
        log,
        r#"{{"case":"{case}","client":"{picture}","selected":"{}","height":[{old},{new}]}}"#,
        mode.items[index]
    )?;
    Ok(changed)
}
