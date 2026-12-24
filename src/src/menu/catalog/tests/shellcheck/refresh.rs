//! Exercise real TrackPopupMenuEx on our non-input desktop. Stop at
//! selection: never invoke the live provider or send system-wide input.
use super::*;

const TIMER: usize = 0x7aba;
#[derive(Default, Clone, Copy)]
struct Highlight {
    menu: HMENU,
    id: u32,
    flags: u32,
}

#[derive(Default, Clone, Copy)]
struct Navigation {
    target: u32,
    ticks: u32,
    revisit: bool,
    siblings: bool,
    nested: bool,
    hover: bool,
    wrap: bool,
    branch: Option<HMENU>,
    deeper: Option<HMENU>,
    visited: u32,
    deep_visits: u32,
}

thread_local! {
    static NAV: Cell<Navigation> = Cell::default();
    static CURRENT: Cell<Highlight> = Cell::default();
}

pub(super) fn observe(w: WPARAM, l: LPARAM) {
    CURRENT.set(Highlight {
        menu: HMENU(l.0 as _),
        id: w.0 as u16 as _,
        flags: (w.0 >> 16) as u32,
    });
}

impl Navigation {
    fn key(&mut self, selection: Highlight) -> Option<VIRTUAL_KEY> {
        self.ticks += 1;
        if self.ticks > 90 {
            return None;
        }
        let Highlight { menu, id, flags } = selection;
        let enabled = !menu.is_invalid() && flags & (MF_SEPARATOR | MF_DISABLED | MF_GRAYED).0 == 0;
        let popup = enabled && flags & MF_POPUP.0 != 0;
        if std::mem::take(&mut self.wrap) {
            return Some(VK_DOWN);
        }
        if let Some(parent) = self.branch {
            if !menu.is_invalid() && menu != parent {
                if self.nested && popup && self.deeper.is_none() {
                    self.deeper = Some(menu);
                    return Some(VK_RIGHT);
                }
                if self.deeper.is_some_and(|outer| menu != outer) {
                    self.deep_visits += 1;
                } else {
                    self.visited += 1;
                }
                return Some(VK_LEFT);
            }
            self.branch = None;
            self.deeper = None;
            return Some(VK_DOWN);
        }
        if enabled && !popup && id == self.target {
            if std::mem::take(&mut self.revisit) {
                self.wrap = self.siblings;
                return Some(VK_LEFT);
            }
            // Reopened displays can be held by USER32 after handle retirement.
            // Only the selection verifier, never this driver, decides validity.
            if id <= LAST || unsafe { IsMenu(menu) }.as_bool() {
                let state = unsafe { GetMenuState(menu, id, MF_BYCOMMAND) };
                if state == u32::MAX
                    || state & (MF_DISABLED | MF_GRAYED | MF_POPUP | MF_SEPARATOR).0 != 0
                    || state & MFS_HILITE.0 == 0
                {
                    return None;
                }
            }
            return Some(VK_RETURN);
        }
        if self.target > LAST && popup {
            // The attached branch is last, even when a skin reorders siblings.
            if id as i32 + 1 == unsafe { GetMenuItemCount(Some(menu)) } {
                return Some(VK_RIGHT);
            }
            if self.siblings && !self.revisit {
                self.branch = Some(menu);
                return Some(VK_RIGHT);
            }
        }
        Some(VK_DOWN)
    }
}

unsafe extern "system" fn tick(hwnd: HWND, _: u32, _: usize, _: u32) {
    let mut nav = NAV.get();
    let selection = CURRENT.get();
    let key = nav.key(selection);
    NAV.set(nav);
    let Some(key) = key else {
        let _ = unsafe { EndMenu() };
        return;
    };
    if key == VK_RETURN && nav.hover {
        // Inject only notifications into this private route. The real menu
        // still owns the highlighted item and returns the selected command.
        let menu = LPARAM(selection.menu.0 as _);
        for (flags, id) in [
            ((MF_SEPARATOR | MF_MOUSESELECT).0, 0),
            (selection.flags | MF_MOUSESELECT.0, selection.id),
        ] {
            forward(hwnd, WM_MENUSELECT, WPARAM(((flags << 16) | id) as _), menu);
        }
    }
    let _ = unsafe { PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(key.0 as _), LPARAM(1)) };
}

#[test]
#[ignore = "live desktop background on a private desktop; resolve only, no invocation"]
fn private_refresh_sequence() -> AppResult<()> {
    background(false)
}

#[test]
#[ignore = "private desktop; select each management command without dispatching it"]
fn private_desktop_management() -> AppResult<()> {
    background(true)
}

fn background(management: bool) -> AppResult<()> {
    crate::fixture::project_target()?;
    crate::check::menus::private(move || {
        with_owner("desktop-background", |hwnd| {
            let dir = Bound::directory(std::path::Path::new(&shell::desktop_directory(false)?))?;
            let req = Request {
                items: &[],
                mode: Mode::Native,
                owner: hwnd,
                at: POINT { x: 60, y: 50 },
                ..request(&dir)
            };
            // Cross first visit / reopen with direct navigation / visiting
            // other submenus, in a single TrackPopupMenuEx session.
            let rounds = if management {
                desktop_submenu::COMMANDS.len() * 7
            } else {
                54
            };
            for round in 0..rounds {
                let index = round % desktop_submenu::COMMANDS.len();
                let scenario = round / desktop_submenu::COMMANDS.len();
                let mut report = Report::default();
                let native = Native::query_original(
                    &req,
                    false,
                    Some(Default::default()),
                    &mut report,
                    &|| dir.validate(),
                )?;
                let menu = native.popup.0;
                let submenu = desktop_submenu::Submenu::attach(menu)?;
                let id = if management {
                    let child = unsafe { GetSubMenu(menu, GetMenuItemCount(Some(menu)) - 1) };
                    layout::ids(child)?[index]
                } else {
                    entries(&native)?
                        .into_iter()
                        .find(|r| r.raw.as_deref() == Some("refresh"))
                        .ok_or("missing refresh")?
                        .id
                };
                if round == 0 {
                    println!(
                        "source={} shell_dll_loaded={}",
                        report.source,
                        unsafe { GetModuleHandleW(w!("shell.dll")) }.is_ok()
                    );
                }
                CURRENT.set(Highlight::default());
                NAV.set(Navigation {
                    target: id,
                    revisit: management && (scenario % 2 == 1 || scenario == 6),
                    siblings: management && scenario >= 2,
                    nested: management && scenario >= 4,
                    hover: management && scenario == 6,
                    ..Default::default()
                });
                let focus = unsafe { GetFocus() };
                assert_ne!(unsafe { SetTimer(Some(hwnd), TIMER, 15, Some(tick)) }, 0);
                let pick =
                    native.track_original(&req, Some(submenu), &|| dir.validate(), &mut report);
                unsafe { KillTimer(Some(hwnd), TIMER) }.map_err(error)?;
                assert_eq!(unsafe { GetFocus() }, focus);
                assert!(unsafe { GetCapture() }.is_invalid());
                assert_eq!(report.count, 0);
                if management {
                    let nav = NAV.get();
                    println!(
                        "scenario={scenario} command={index} siblings={} nested={} hover={}",
                        nav.visited, nav.deep_visits, nav.hover
                    );
                    assert!(!nav.revisit && (!nav.siblings || nav.visited > 0));
                    let Some(original::Pick::Host(choice)) = pick? else {
                        return Err(format!("round {round}: expected management command"));
                    };
                    assert_eq!(choice, desktop_submenu::COMMANDS[index].1);
                    continue;
                }
                let Some(original::Pick::Shell(selected)) = pick? else {
                    return Err(format!("round {round}: expected refresh"));
                };
                assert_eq!(selected.verb.as_deref(), Some("refresh"));
                assert_eq!(selected.offset, native.offset(id)?);
                selected.verify(&native)?;
            }
            let name = if management { "management" } else { "refresh" };
            println!("{name} selections={rounds} invocations=0");
            Ok(())
        })
    })
}
