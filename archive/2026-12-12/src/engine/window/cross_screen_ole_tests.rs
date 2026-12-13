//! Captured canvas -> native OLE -> sibling desktop. All HWNDs, input
//! messages and files belong to an inactive private Win32 desktop.
use super::*;
use crate::desktop::{NativeEntry, Pidl};
use organizer::DesktopPlacementMode::{self, Free};
use windows::Win32::{
    Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, POINTL, S_OK},
    System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
    UI::Shell::SHCreateItemFromParsingName,
};
use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};

struct PrivateDesktop(HDESK, HDESK);
impl PrivateDesktop {
    fn enter(name: &str) -> Result<Self> {
        let name = shell::wide(Path::new(name));
        unsafe {
            let previous = GetThreadDesktop(GetCurrentThreadId());
            // Deliberately lacks DESKTOP_SWITCHDESKTOP; never activate it.
            let access = DESKTOP_READOBJECTS
                | DESKTOP_CREATEWINDOW
                | DESKTOP_CREATEMENU
                | DESKTOP_HOOKCONTROL
                | DESKTOP_ENUMERATE
                | DESKTOP_WRITEOBJECTS;
            let owned = CreateDesktopW(
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                access,
                std::ptr::null(),
            );
            if owned.is_null() {
                return Err(windows::core::Error::from_thread().into());
            }
            if SetThreadDesktop(owned) == 0 {
                let error = windows::core::Error::from_thread();
                CloseDesktop(owned);
                return Err(error.into());
            }
            Ok(Self(owned, previous))
        }
    }
}
impl Drop for PrivateDesktop {
    fn drop(&mut self) {
        unsafe {
            SetThreadDesktop(self.1);
            CloseDesktop(self.0);
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { OleUninitialize() }
    }
}

fn send(hwnd: HWND, message: u32, point: Point) {
    unsafe {
        SendMessageW(
            hwnd,
            message,
            Some(WPARAM(usize::from(message != WM_LBUTTONUP))),
            Some(LPARAM(
                (point.x as u16 as usize | ((point.y as u16 as usize) << 16)) as isize,
            )),
        );
    }
}

fn thread_button(held: bool) -> Result<()> {
    let mut state = [0u8; 256];
    unsafe {
        if keys::GetKeyboardState(state.as_mut_ptr()) == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        state[usize::from(keys::VK_LBUTTON)] = u8::from(held) << 7;
        if keys::SetKeyboardState(state.as_ptr()) == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
    }
    Ok(())
}

const AREAS: [RECT; 2] = [
    RECT {
        left: 37,
        top: 29,
        right: 687,
        bottom: 509,
    },
    RECT {
        left: 764,
        top: 72,
        right: 1414,
        bottom: 552,
    },
];
const GAP: POINT = POINT { x: 723, y: 250 };
const FIRST_RELEASE: Point = Point { x: 206, y: 145 };
const GRID_FIRST_CELL: Point = Point { x: 110, y: 100 };

fn directory_link(link: &Path, target: &Path) -> Result<()> {
    if std::os::windows::fs::symlink_dir(target, link).is_err() {
        use std::os::windows::process::CommandExt;
        let cmd = PathBuf::from(std::env::var_os("SystemRoot").ok_or("missing SystemRoot")?)
            .join("System32/cmd.exe");
        let status = std::process::Command::new(cmd)
            .args(["/D", "/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .creation_flags(0x08000000)
            .status()?;
        if !status.success() {
            return Err("无法创建私有目录重解析夹具".into());
        }
    }
    Ok(())
}

struct Fixture {
    layers: [DesktopLayer; 2],
    gap: WindowHandle,
    _class: Class,
    _parent: WindowHandle,
    paths: [PathBuf; 2],
    obstacle: PathBuf,
    inventory: Inventory,
    seats: PathBuf,
    root: PathBuf,
    _ole: Apartment,
    _desk: PrivateDesktop,
    _layer_classes: std::sync::MutexGuard<'static, ()>,
}

impl Fixture {
    fn create() -> Result<Self> {
        Self::create_with(false)
    }

    fn create_with(reparse: bool) -> Result<Self> {
        let layer_classes = lock_layer_fixtures();
        let tag = format!(
            "peer-handoff-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        );
        let desk = PrivateDesktop::enter(&tag)?;
        unsafe {
            OleInitialize(None)?;
        }
        let ole = Apartment;
        let root = std::env::temp_dir().join("desktop-drawing").join(tag);
        fs::create_dir_all(&root)?;
        let paths = [
            root.join(if reparse {
                "directory-link"
            } else {
                "first.txt"
            }),
            root.join("second.txt"),
        ];
        if reparse {
            let target = root.join("directory-target");
            fs::create_dir(&target)?;
            directory_link(&paths[0], &target)?;
        }
        let obstacle = root.join("occupied");
        let row = |path: &Path, x, y, folder| -> Result<NativeEntry> {
            if folder {
                if !path.is_dir() {
                    fs::create_dir(path)?;
                }
            } else {
                fs::write(path, path.file_name().unwrap().to_string_lossy().as_bytes())?;
            }
            Ok(NativeEntry {
                path: path.into(),
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                item: unsafe {
                    SHCreateItemFromParsingName(PCWSTR(shell::wide(path).as_ptr()), None)?
                },
                desktop_pidl: Rc::new(Pidl(std::ptr::null_mut())),
                position: Point { x, y },
                folder,
                filesystem: true,
                renamed: None,
            })
        };
        let inventory = Rc::new(RefCell::new(vec![
            row(&paths[0], AREAS[0].left + 70, AREAS[0].top + 30, reparse)?,
            row(&paths[1], AREAS[0].left + 70, AREAS[0].top + 175, false)?,
            row(&obstacle, AREAS[1].left + 465, AREAS[1].top + 50, true)?,
        ]));
        let parent = WindowHandle(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Private desktop parent"),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                1490,
                600,
                None,
                None,
                None,
                None,
            )?
        });
        let class = unsafe { Class::register(LAYER, Some(procedure))? };
        let file = LiveLayout {
            file: root.join("layout.json"),
            legacy: root.join("unused"),
        };
        let make_layer = |i: usize| -> Result<_> {
            let area = Area {
                work: AREAS[i],
                monitor: AREAS[i],
            };
            let host =
                LiveHost::for_open_check(inventory.clone(), area)?.with_organizer_identity(i == 0);
            DesktopLayer::create(
                &class,
                parent.0,
                host,
                area,
                [144, 96][i],
                (i == 0).then_some(&file),
            )
        };
        let layers = [make_layer(0)?, make_layer(1)?];
        let gap = WindowHandle(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                w!("Private ordinary window"),
                WS_CHILD | WS_VISIBLE,
                687,
                100,
                77,
                320,
                Some(parent.0),
                None,
                None,
                None,
            )?
        });
        let seats = root.join("seats.json");
        let screens = cross_screen::Screens::load(inventory.clone(), seats.clone(), None)?;
        for layer in &layers {
            screens.register(layer.window.0, &layer.state, layer.host.clone(), layer.area);
            layer.state.bind_transfer_at(layer.window.0, None)?;
            layer.show()?;
        }
        assert_eq!(unsafe { WindowFromPoint(GAP) }, gap.0);
        Ok(Self {
            layers,
            gap,
            _class: class,
            _parent: parent,
            paths,
            obstacle,
            inventory,
            seats,
            root,
            _ole: ole,
            _desk: desk,
            _layer_classes: layer_classes,
        })
    }

    fn cells(&self, screen: usize, path: &Path) -> Option<Point> {
        let m = self.layers[screen].state.model.borrow();
        let id = m.entries.iter().find(|r| r.path == path)?.id;
        m.visuals
            .iter()
            .find(|v| v.item.id == id)
            .map(|v| v.item.cell)
    }

    fn icon_point(&self, screen: usize, path: &Path) -> Point {
        let m = self.layers[screen].state.model.borrow();
        let id = m.entries.iter().find(|r| r.path == path).unwrap().id;
        let icon = m.visuals.iter().find(|v| v.item.id == id).unwrap().icon;
        Point {
            x: icon.left + 5,
            y: icon.top + 9,
        }
    }

    fn screen_point(&self, screen: usize, point: Point) -> POINT {
        let at = super::screen(self.layers[screen].window.0, point);
        assert_eq!(unsafe { WindowFromPoint(at) }, self.layers[screen].window.0);
        at
    }

    fn set_mode(&self, mode: DesktopPlacementMode) -> Result<()> {
        self.layers[0]
            .state
            .model
            .borrow_mut()
            .commit_layout(organizer::Command::SetDesktopPlacementMode { mode })?;
        Ok(())
    }

    fn down(&self, from: usize, group: bool) -> Result<()> {
        let layer = &self.layers[from];
        if group {
            // Select the two file icons, not the stationary obstacle.
            let mut m = layer.state.model.borrow_mut();
            let ids = self
                .paths
                .iter()
                .map(|path| m.entries.iter().find(|e| e.path == *path).unwrap().id)
                .collect::<Vec<_>>();
            let first = ids[0];
            m.input.select_loose(ids.into_iter().collect(), Some(first));
        }
        thread_button(true)?;
        send(
            layer.window.0,
            WM_LBUTTONDOWN,
            self.icon_point(from, &self.paths[0]),
        );
        assert_eq!(unsafe { keys::GetCapture() }, layer.window.0.0);
        if group {
            assert_eq!(layer.state.model.borrow().input.selected().len(), 2);
        }
        Ok(())
    }

    fn captured(&self, from: usize, release: POINT, group: bool) -> Result<()> {
        self.down(from, group)?;
        thread_button(false)?;
        let work = self.layers[from].area.work;
        send(
            self.layers[from].window.0,
            WM_LBUTTONUP,
            Point {
                x: release.x - work.left,
                y: release.y - work.top,
            },
        );
        Ok(())
    }

    fn native(
        &self,
        from: usize,
        to: usize,
        release: POINT,
        group: bool,
        case: NativeCase,
    ) -> Result<Seen> {
        self.down(from, group)?;
        let origin = &self.layers[from];
        let target = &self.layers[to];
        let work = origin.area.work;
        let gap = Point {
            x: GAP.x - work.left,
            y: GAP.y - work.top,
        };
        assert_eq!(unsafe { WindowFromPoint(GAP) }, self.gap.0);
        assert!(
            origin
                .state
                .should_transfer(origin.window.0, &origin.state.model.borrow(), gap)
                .is_some()
        );
        let receiver = target.window.0;
        let target_state = target.state.clone();
        let target = target
            .state
            .transfer
            .borrow()
            .as_ref()
            .unwrap()
            .registered_target_for_test();
        let seen = Rc::new(RefCell::new(None));
        let record = seen.clone();
        let hover = self.screen_point(
            to,
            if matches!(case, NativeCase::Blocked) {
                self.icon_point(to, &self.obstacle)
            } else {
                Point { x: 335, y: 105 }
            },
        );
        let changed = self.paths[0].clone();
        let foreign =
            shell::drag_drop::explorer_file_data_for_test(origin.window.0, &self.paths[0])?;
        transfer::RELEASE_POINT.set(Some(release));
        shell::drag_drop::with_native_loop(
            Box::new(move |data, source, allowed, immediate| {
                let result = (|| -> Result<_> {
                    let held = unsafe { source.QueryContinueDrag(false, MK_LBUTTON) };
                    let pt = POINTL {
                        x: hover.x,
                        y: hover.y,
                    };
                    let mut before = allowed;
                    // A different IDataObject for the exact same file never acquires peer authority.
                    unsafe {
                        target.DragEnter(&foreign, MK_LBUTTON, pt, &mut before)?;
                    }
                    let foreign_ghosts = target_state.model.borrow().visiting.len();
                    unsafe {
                        target.DragLeave()?;
                    }
                    let mut offer = allowed;
                    if !matches!(case, NativeCase::Sparse) {
                        unsafe {
                            target.DragEnter(data, MK_LBUTTON, pt, &mut offer)?;
                        }
                    } else {
                        offer = DROPEFFECT_NONE;
                    }
                    let (ghosts, painted_pixels) = {
                        unsafe {
                            let _ = UpdateWindow(receiver);
                        }
                        let m = target_state.model.borrow();
                        let pixels = if let Some(ghost) = m.visiting.first() {
                            m.render
                                .presented_rgba(ghost.rect)?
                                .chunks_exact(4)
                                .filter(|pixel| pixel[3] > 30)
                                .count()
                        } else {
                            0
                        };
                        (m.visiting.len(), pixels)
                    };
                    let cursor = unsafe { source.GiveFeedback(offer) };
                    let mut native_drop = DROPEFFECT_NONE;
                    if matches!(case, NativeCase::NativePeerDrop) {
                        native_drop = allowed;
                        unsafe {
                            target.Drop(data, MODIFIERKEYS_FLAGS(0), pt, &mut native_drop)?;
                        }
                    }
                    if matches!(case, NativeCase::SourceGone) {
                        fs::rename(&changed, changed.with_extension("moved"))?;
                        fs::write(&changed, "replacement")?;
                    }
                    let release = unsafe {
                        source.QueryContinueDrag(
                            matches!(case, NativeCase::Escape),
                            MODIFIERKEYS_FLAGS(0),
                        )
                    };
                    if matches!(case, NativeCase::ReturnToOrigin) && release == DRAGDROP_S_DROP {
                        native_drop = allowed;
                        unsafe {
                            target.Drop(data, MODIFIERKEYS_FLAGS(0), pt, &mut native_drop)?;
                        }
                    }
                    unsafe {
                        target.DragLeave()?;
                    }
                    Ok(Seen {
                        held,
                        offer,
                        ghosts,
                        painted_pixels,
                        cursor,
                        release,
                        native_drop,
                        foreign_ghosts,
                    })
                })();
                let status = result
                    .as_ref()
                    .map_or(DRAGDROP_S_CANCEL, |seen| seen.release);
                record.replace(Some(result));
                *immediate = record
                    .borrow()
                    .as_ref()
                    .and_then(|result| result.as_ref().ok())
                    .map_or(DROPEFFECT_NONE, |seen| seen.native_drop);
                status
            }),
            || send(origin.window.0, WM_MOUSEMOVE, gap),
        );
        transfer::RELEASE_POINT.set(None);
        thread_button(false)?;
        let seen = seen
            .borrow_mut()
            .take()
            .ok_or("native drag was not entered")??;
        assert_eq!(seen.held, S_OK);
        assert_eq!(seen.foreign_ghosts, 0);
        assert!(unsafe { keys::GetCapture() }.is_null());
        assert!(
            self.layers
                .iter()
                .all(|layer| layer.state.model.borrow().visiting.is_empty())
        );
        Ok(seen)
    }

    fn disk_seat(&self, expected_screen: usize, path: &Path) -> Result<Point> {
        let screens =
            cross_screen::Screens::load(self.inventory.clone(), self.seats.clone(), None)?;
        let mut rows = self.inventory.borrow().clone();
        rows.iter_mut().find(|r| r.path == path).unwrap().position = Point {
            x: AREAS[1 - expected_screen].left + 100,
            y: AREAS[1 - expected_screen].top + 100,
        };
        screens.project(
            &mut rows,
            &self
                .layers
                .iter()
                .map(|layer| layer.area)
                .collect::<Vec<_>>(),
        );
        let row = rows.iter().find(|r| r.path == path).unwrap();
        assert!(self.layers[expected_screen].area.contains(row.position));
        Ok(row.position)
    }

    fn assert_first_landed(&self, expected: Point) -> Result<()> {
        assert_eq!(self.cells(0, &self.paths[0]), None);
        assert_eq!(self.cells(1, &self.paths[0]), Some(expected));
        let seat = self.disk_seat(1, &self.paths[0])?;
        let m = self.layers[1].state.model.borrow();
        assert_eq!(
            seat,
            Point {
                x: AREAS[1].left + expected.x + m.profile.inset.x,
                y: AREAS[1].top + expected.y
            }
        );
        assert_eq!(fs::read(&self.paths[0])?, b"first.txt");
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum NativeCase {
    NativePeerDrop,
    Sparse,
    Blocked,
    Escape,
    SourceGone,
    ReturnToOrigin,
    External,
}

struct Seen {
    held: windows::core::HRESULT,
    offer: DROPEFFECT,
    ghosts: usize,
    painted_pixels: usize,
    cursor: windows::core::HRESULT,
    release: windows::core::HRESULT,
    native_drop: DROPEFFECT,
    foreign_ghosts: usize,
}

#[test]
fn canvas_release_without_final_move_is_the_reference_for_the_ole_handoff() -> Result<()> {
    let fixture = Fixture::create()?;
    let release = fixture.screen_point(1, FIRST_RELEASE);
    fixture.captured(0, release, false)?;
    fixture.assert_first_landed(GRID_FIRST_CELL)
}

#[test]
fn gap_promotion_to_ole_hands_off_to_the_same_grid_seat_without_a_native_drop() -> Result<()> {
    let fixture = Fixture::create()?;
    let before = fixture.cells(0, &fixture.paths[0]).unwrap();
    let release = fixture.screen_point(1, FIRST_RELEASE);
    let seen = fixture.native(0, 1, release, false, NativeCase::NativePeerDrop)?;
    assert_eq!(
        seen.offer, DROPEFFECT_LINK,
        "internal OLE transport effect only"
    );
    assert_eq!(
        seen.cursor, S_OK,
        "neutral application cursor, not Shell link cursor"
    );
    assert_eq!(seen.ghosts, 1);
    assert!(
        seen.painted_pixels > 0,
        "the ghost reached the private layered DIB"
    );
    assert_eq!(
        seen.native_drop, DROPEFFECT_NONE,
        "the target never commits via native Drop"
    );
    assert_eq!(seen.release, DRAGDROP_S_CANCEL, "no native file operation");
    assert_eq!(
        fixture.layers[0].state.model.borrow().last["kind"],
        "cross-screen-drop"
    );
    fixture.assert_first_landed(GRID_FIRST_CELL)?;
    let cold = fixture.disk_seat(1, &fixture.paths[0])?;
    let observed = json!({
        "source_before":[before.x,before.y],
        "source_after":fixture.cells(0, &fixture.paths[0]).map(|point|[point.x,point.y]),
        "target_after":fixture.cells(1, &fixture.paths[0]).map(|point|[point.x,point.y]),
        "target_expected":[GRID_FIRST_CELL.x, GRID_FIRST_CELL.y],
        "pointer_up_screen":[release.x,release.y],
        "pointer_up_source_client":[release.x - AREAS[0].left, release.y - AREAS[0].top],
        "cold_seat_screen":[cold.x,cold.y],
        "ole_returned_cancel":seen.release == DRAGDROP_S_CANCEL,
        "ole_reported_no_native_drop":seen.native_drop == DROPEFFECT_NONE,
        "foreign_payload_never_previews_peer":seen.foreign_ghosts == 0,
        "hover_ghost_pixels_with_alpha_over_30":seen.painted_pixels,
        "file_unchanged":fs::read(&fixture.paths[0])? == b"first.txt",
        "boundary":"private layered HWNDs, actual WndProc and IDropSource/IDropTarget; synthetic OLE loop and final cursor coordinate",
    });
    let report = fixture.root.join("observed.json");
    fs::write(&report, serde_json::to_vec_pretty(&observed)?)?;
    println!("peer handoff evidence: {}", report.display());
    Ok(())
}

#[test]
fn ole_handoff_supports_group_grip_free_mode_and_both_directions_even_without_peer_hover()
-> Result<()> {
    let fixture = Fixture::create()?;
    fixture.set_mode(Free)?;
    let release = fixture.screen_point(1, Point { x: 239, y: 130 });
    let first = fixture.native(0, 1, release, true, NativeCase::Sparse)?;
    assert_eq!(first.release, DRAGDROP_S_CANCEL);
    assert_eq!(first.ghosts, 0);
    let cell_1 = fixture.cells(1, &fixture.paths[0]).unwrap();
    let first_icon = {
        let model = fixture.layers[1].state.model.borrow();
        Visual::icon_rect(cell_1, &model.profile)
    };
    assert_eq!(
        (first_icon.left, first_icon.top),
        (239 - 5 * 96 / 144, 130 - 9 * 96 / 144),
        "Free mode preserves the physical grab offset at the released icon edge"
    );

    assert_eq!(
        fixture.layers[1]
            .state
            .model
            .borrow()
            .input
            .selected()
            .len(),
        2
    );
    let other = fixture.cells(1, &fixture.paths[1]).unwrap();
    assert_eq!(
        other.y - cell_1.y,
        145 * 96 / 144,
        "physical grab geometry scales as a group"
    );
    assert_eq!(other.x, cell_1.x);
    let release = fixture.screen_point(0, Point { x: 344, y: 204 });
    let reverse = fixture.native(1, 0, release, true, NativeCase::Sparse)?;
    assert_eq!(reverse.release, DRAGDROP_S_CANCEL);
    assert_eq!(
        fixture.layers[0]
            .state
            .model
            .borrow()
            .input
            .selected()
            .len(),
        2
    );
    for path in &fixture.paths {
        assert!(fixture.cells(0, path).is_some());
        assert!(fixture.cells(1, path).is_none());
        fixture.disk_seat(0, path)?;
    }
    Ok(())
}

#[test]
fn blocked_peer_escape_and_replaced_source_do_not_commit_a_crossing() -> Result<()> {
    let fixture = Fixture::create()?;
    let before = fixture.cells(0, &fixture.paths[0]);
    let blocked = fixture.screen_point(1, fixture.icon_point(1, &fixture.obstacle));
    let seen = fixture.native(0, 1, blocked, false, NativeCase::Blocked)?;
    assert_eq!(seen.offer, DROPEFFECT_NONE);
    assert_eq!(seen.release, DRAGDROP_S_CANCEL);
    assert_eq!(seen.ghosts, 0);
    let blank = fixture.screen_point(1, FIRST_RELEASE);
    for case in [NativeCase::Escape, NativeCase::SourceGone] {
        let seen = fixture.native(0, 1, blank, false, case)?;
        assert_eq!(seen.release, DRAGDROP_S_CANCEL);
        assert_eq!(fixture.cells(0, &fixture.paths[0]), before);
        assert_eq!(fixture.cells(1, &fixture.paths[0]), None);
        assert!(!fixture.seats.exists());
    }
    Ok(())
}

#[test]
fn same_origin_returns_keep_the_existing_route_and_external_releases_are_allowed() -> Result<()> {
    let fixture = Fixture::create()?;
    let before = fixture.cells(0, &fixture.paths[0]);
    let release = fixture.screen_point(0, Point { x: 335, y: 105 });
    let retained = fixture.native(0, 0, release, false, NativeCase::ReturnToOrigin)?;
    assert_eq!(retained.release, DRAGDROP_S_DROP);
    assert_eq!(retained.native_drop, DROPEFFECT_LINK);
    assert_ne!(fixture.cells(0, &fixture.paths[0]), before);
    assert!(fixture.cells(1, &fixture.paths[0]).is_none());
    assert!(!fixture.seats.exists());

    let before = fixture.cells(0, &fixture.paths[0]);
    let external = fixture.native(0, 1, GAP, false, NativeCase::External)?;
    assert_eq!(external.release, DRAGDROP_S_DROP);
    assert_eq!(fixture.cells(0, &fixture.paths[0]), before);
    assert!(
        !fixture.seats.exists(),
        "unrelated HWND does not trigger a desktop placement"
    );
    Ok(())
}

#[test]
fn crossing_rolls_back_layout_when_the_seat_destination_cannot_be_replaced() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
    let fixture = Fixture::create()?;
    fixture.set_mode(DesktopPlacementMode::Grid)?;
    let out = fixture.screen_point(1, FIRST_RELEASE);
    fixture.captured(0, out, false)?;
    fixture.assert_first_landed(GRID_FIRST_CELL)?;
    let layout = fixture.root.join("layout.json");
    let before_layout = fs::read(&layout)?;
    let before_seats = fs::read(&fixture.seats)?;
    let before_inventory = fixture
        .inventory
        .borrow()
        .iter()
        .map(|r| r.position)
        .collect::<Vec<_>>();
    let before_revision = fixture.layers[0]
        .state
        .model
        .borrow()
        .workspace
        .as_ref()
        .unwrap()
        .model
        .revision();
    let back = fixture.screen_point(0, Point { x: 310, y: 217 });
    let stays = || {
        assert_eq!(fixture.cells(0, &fixture.paths[0]), None);
        assert_eq!(fixture.cells(1, &fixture.paths[0]), Some(GRID_FIRST_CELL));
        assert_eq!(
            fixture
                .inventory
                .borrow()
                .iter()
                .map(|r| r.position)
                .collect::<Vec<_>>(),
            before_inventory
        );
        assert_eq!(
            fixture.layers[0]
                .state
                .model
                .borrow()
                .workspace
                .as_ref()
                .unwrap()
                .model
                .revision(),
            before_revision
        );
    };

    // Reading/staging both files can succeed. Denying DELETE sharing only
    // fails the second replacement, after the primary file was published.
    let handle = fs::OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .open(&fixture.seats)?;
    let seen = fixture.native(1, 0, back, false, NativeCase::Sparse)?;
    assert_eq!(seen.release, DRAGDROP_S_CANCEL);
    assert!(
        fixture.layers[1].state.model.borrow().last["error"]
            .as_str()
            .is_some()
    );
    stays();
    assert_eq!(fs::read(&layout)?, before_layout);
    assert_eq!(fs::read(&fixture.seats)?, before_seats);
    drop(handle);

    // This error is known before any replacement and must not touch either view.
    let saved = fixture.root.join("seats-sentinel.json");
    fs::rename(&fixture.seats, &saved)?;
    fs::create_dir(&fixture.seats)?;
    let seen = fixture.native(1, 0, back, false, NativeCase::Sparse)?;
    assert_eq!(seen.release, DRAGDROP_S_CANCEL);
    assert!(
        fixture.layers[1].state.model.borrow().last["error"]
            .as_str()
            .is_some()
    );
    stays();
    assert_eq!(fs::read(&layout)?, before_layout);
    assert!(fixture.seats.is_dir());
    assert_eq!(fs::read(saved)?, before_seats);
    Ok(())
}

#[test]
fn confirmed_reparse_entry_does_not_share_its_new_screen_with_a_replacement() -> Result<()> {
    let fixture = Fixture::create_with(true)?;
    let source = &fixture.paths[0];
    assert!(crate::host::observe_file(source).is_none());
    let key = shell::drag_drop::EntryWitness::read(source)?.into_key();
    let before = fixture.inventory.borrow().clone();
    let release = fixture.screen_point(1, FIRST_RELEASE);
    let seen = fixture.native(0, 1, release, false, NativeCase::Sparse)?;
    assert_eq!(seen.release, DRAGDROP_S_CANCEL);
    assert_eq!(fixture.cells(0, source), None);
    assert_eq!(fixture.cells(1, source), Some(GRID_FIRST_CELL));
    let json: Value = serde_json::from_slice(&fs::read(&fixture.seats)?)?;
    assert_eq!(
        json[source.to_string_lossy().as_ref()]["witness"],
        key.as_str()
    );
    fixture.disk_seat(1, source)?;

    // The same path and even the same underlying directory are insufficient.
    fs::rename(source, fixture.root.join("original-link"))?;
    directory_link(source, &fixture.root.join("directory-target"))?;
    assert!(shell::drag_drop::EntryWitness::read(source)?.into_key() != key);
    let mut rows = before.clone();
    let recovered =
        cross_screen::Screens::load(fixture.inventory.clone(), fixture.seats.clone(), None)?;
    recovered.project(
        &mut rows,
        &fixture
            .layers
            .iter()
            .map(|layer| layer.area)
            .collect::<Vec<_>>(),
    );
    let position = |rows: &[NativeEntry]| {
        rows.iter()
            .find(|row| row.path == *source)
            .unwrap()
            .position
    };
    assert_eq!(position(&rows), position(&before));
    Ok(())
}
