//! Only compare HWND equality at trial model points; never query the contents
//! of a covering window or the underlying native list. All coordinates are
//! physical, selected before authorization and fixed until postflight.
use super::*;
use crate::{
    model::{Desktop, Point},
    screens::Layout,
};

pub(super) const BLOCKED: &str = "工作区内没有可核实的未遮挡样本格与空白格";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Witness {
    pub icon: Point,
    pub blank: Point,
}

fn point(p: Point) -> POINT {
    POINT { x: p.x, y: p.y }
}

fn target(p: Point, hwnd: HWND) -> bool {
    (unsafe { WindowFromPoint(point(p)) }) == hwnd
}

impl Witness {
    pub(super) fn plan(host: Host) -> AppResult<Self> {
        let layout = Layout::physical()?;
        let mut desktop = Desktop::default();
        let items = samples::NAMES.map(|name| Item {
            name: name.into(),
            source: OsString::new(),
        });
        layout.reflow(&items, true, &mut desktop)?;
        let slots = desktop
            .grid_centers()
            .filter(|p| layout.monitors.iter().any(|m| m.work.contains(*p)))
            .collect::<Vec<_>>();
        let mut open = slots.iter().copied().filter(|&p| target(p, host.native));
        let icon = open.next().ok_or(BLOCKED)?;
        desktop.anchor_sample(icon)?;
        let blank = slots
            .iter()
            .copied()
            .rev()
            .find(|&p| desktop.hit(p).is_none() && target(p, host.native))
            .ok_or(BLOCKED)?;
        let witness = Self { icon, blank };
        witness.validate(&desktop)?;
        witness.require(host.native)?;
        Ok(witness)
    }

    pub(super) fn validate(self, desktop: &Desktop) -> AppResult<()> {
        if desktop.hit(self.icon) != Some(0) || desktop.hit(self.blank).is_some() {
            return Err("试验项目和空白命中不符".into());
        }
        Ok(())
    }

    pub(super) fn require(self, hwnd: HWND) -> AppResult<()> {
        if !target(self.icon, hwnd) || !target(self.blank, hwnd) {
            return Err(BLOCKED.into());
        }
        Ok(())
    }

    pub(super) fn log(self, phase: &str, expected: HWND) -> AppResult<()> {
        let hit = self.require(expected);
        let (i, b) = (self.icon, self.blank);
        println!(
            r#"{{"trial":"hit","phase":"{phase}","icon":[{},{}],"blank":[{},{}],"both":{}}}"#,
            i.x,
            i.y,
            b.x,
            b.y,
            hit.is_ok()
        );
        hit
    }

    pub(super) fn points(self) -> (POINT, POINT) {
        (point(self.icon), point(self.blank))
    }

    pub(super) fn publish(self, hwnd: HWND) -> AppResult<()> {
        for (slot, n) in [self.icon.x, self.icon.y, self.blank.x, self.blank.y]
            .into_iter()
            .enumerate()
        {
            let value =
                usize::try_from(i64::from(n) - i64::from(i32::MIN) + 1).map_err(|_| "坐标超界")?;
            unsafe {
                SetPropW(
                    hwnd,
                    &HSTRING::from(format!("TrialPoint.{slot}")),
                    Some(HANDLE(value as _)),
                )
            }
            .map_err(error)?;
        }
        Ok(())
    }

    pub(super) fn read(hwnd: HWND) -> AppResult<Self> {
        let read = |slot| {
            let raw =
                unsafe { GetPropW(hwnd, &HSTRING::from(format!("TrialPoint.{slot}"))) }.0 as usize;
            raw.checked_sub(1)
                .and_then(|n| u32::try_from(n).ok())
                .map(|n| (n as i32).wrapping_add(i32::MIN))
                .ok_or("试验命中点缺失")
        };
        Ok(Self {
            icon: Point {
                x: read(0)?,
                y: read(1)?,
            },
            blank: Point {
                x: read(2)?,
                y: read(3)?,
            },
        })
    }
}
