//! Explicit live session: own children of DefView; a separate watchdog owns
//! the exact Explorer list visibility. Neither process changes Shell settings.
use super::*;
use crate::{
    badge_settings::{Appearances, Choices, Control, Overrides, Store},
    desktop::{CatalogueError, MissingFile, NativeView, ViewVisibility},
    live::{Inventory, LiveHost, preserve_confirmed_renames},
    shell::background::{REFRESH_MESSAGE, explorer},
    takeover_recovery::{self, Recovery},
};
use std::time::{Duration, Instant};
use windows::{Win32::Foundation::RECT, core::PCWSTR};
use windows_sys::Win32::UI::HiDpi::{GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext};

#[path = "icon_review.rs"]
mod icon_review;

#[path = "desktop_changes.rs"]
mod desktop_changes;
use desktop_changes::{Changes, FileChanges, ShellChanges};

const CONTROL: PCWSTR = w!("DesktopOrganizer.SelfDrawDesktop.Control.v1");
const LAYER: PCWSTR = w!("DesktopOrganizer.SelfDrawDesktop.Layer.v1");
const STATUS: u32 = WM_APP + 71;
const CHECK: usize = 25;
const REVIEW_ICON: usize = 904;
const MENU_SETTLED: usize = 905;
const MENU_SETTLE_MS: u32 = 240;
const PRODUCT_TRAY: usize = 1 << 29;

pub(super) fn is_own_layer(window: HWND) -> bool {
    let mut pid = 0;
    let mut class = [0u16; 64];
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
        if pid != std::process::id() {
            return false;
        }
        let len = GetClassNameW(window, &mut class).max(0) as usize;
        &class[..len] == LAYER.as_wide()
    }
}

/// Win32 window classes belong to the process, not to each private desktop.
#[cfg(test)]
fn lock_layer_fixtures() -> std::sync::MutexGuard<'static, ()> {
    static LAYER_FIXTURES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LAYER_FIXTURES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
pub(super) fn with_owned_layer_fixtures(check: impl FnOnce([HWND; 2]) -> Result<()>) -> Result<()> {
    let _layer_classes = lock_layer_fixtures();
    unsafe {
        let class = Class::register(LAYER, Some(procedure))?;
        let create = || {
            CreateWindowExW(
                WS_EX_NOACTIVATE,
                class.0,
                w!(""),
                WS_POPUP,
                0,
                0,
                80,
                80,
                None,
                None,
                Some(class.1),
                None,
            )
            .map(WindowHandle)
        };
        let [source, peer] = [create()?, create()?];
        check([source.0, peer.0])
    }
}

struct Class(PCWSTR, HINSTANCE);
impl Class {
    unsafe fn register(name: PCWSTR, procedure: WNDPROC) -> Result<Self> {
        unsafe {
            let instance = HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
                std::ptr::null(),
            ));
            if RegisterClassW(&WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: procedure,
                // The shared procedure sets the client cursor; non-client
                // requests still take the native parent/default route.
                lpszClassName: name,
                ..Default::default()
            }) == 0
            {
                return Err(windows::core::Error::from_thread().into());
            }
            Ok(Self(name, instance))
        }
    }
}
impl Drop for Class {
    fn drop(&mut self) {
        unsafe {
            let _ = UnregisterClassW(self.0, Some(self.1));
        }
    }
}
struct WindowHandle(HWND);
impl Drop for WindowHandle {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.0)).as_bool() {
                SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
                let _ = ShowWindow(self.0, SW_HIDE);
                let _ = DestroyWindow(self.0);
            }
        }
    }
}
struct LiveLayout {
    file: PathBuf,
    legacy: PathBuf,
}

struct DesktopLayer {
    // Windows callbacks are detached before dropping their Model.
    window: WindowHandle,
    state: Rc<Window>,
    host: Rc<LiveHost>,
    area: Area,
}
impl DesktopLayer {
    fn create(
        class: &Class,
        parent: HWND,
        host: LiveHost,
        area: Area,
        dpi: u32,
        layout_state: Option<&LiveLayout>,
    ) -> Result<Self> {
        unsafe {
            // Cross-process child creation must match the actual parent's
            // awareness; restore our physical-coordinate context immediately.
            let parent_dpi = GetWindowDpiAwarenessContext(parent.0);
            let original_dpi = SetThreadDpiAwarenessContext(parent_dpi);
            if original_dpi.is_null() {
                return Err("不能按 Explorer 父窗口 DPI 创建桌面层".into());
            }
            let layer = (|| -> Result<WindowHandle> {
                let mut corners = [
                    POINT {
                        x: area.work.left,
                        y: area.work.top,
                    },
                    POINT {
                        x: area.work.right,
                        y: area.work.bottom,
                    },
                ];
                MapWindowPoints(None, Some(parent), &mut corners);
                Ok(WindowHandle(CreateWindowExW(
                    WS_EX_LAYERED,
                    class.0,
                    w!(""),
                    WS_CHILD | WS_CLIPSIBLINGS,
                    corners[0].x,
                    corners[0].y,
                    corners[1].x - corners[0].x,
                    corners[1].y - corners[0].y,
                    Some(parent),
                    None,
                    Some(class.1),
                    None,
                )?))
            })();
            SetThreadDpiAwarenessContext(original_dpi);
            let window = layer?;
            let mut bounds = RECT::default();
            GetWindowRect(window.0, &mut bounds)?;
            if bounds != area.work || GetParent(window.0)? != parent {
                return Err(format!("桌面子层物理工作区不符：{bounds:?} / {:?}", area.work).into());
            }
            let directory = host.desktop_directory()?;
            let mut model = Model::with_layout(
                &host,
                area,
                dpi,
                layout_state.map(|layout| Some(layout.file.clone())),
                layout_state.map(|layout| layout.legacy.as_path()),
            )?;
            // Publish a complete alpha frame while hidden, before acquiring
            // permission to touch the Explorer list's visibility.
            model.paint(window.0, &host)?;
            let host = Rc::new(host);
            let state = Rc::new(Window {
                host: host.clone(),
                model: RefCell::new(model),
                busy: Cell::new(false),
                inspect: None,
                transfer: RefCell::new(None),
                target_cache: Default::default(),
                folder_icons: RefCell::new(None),
            });
            if directory.is_some() {
                state.bind_transfer_at(window.0, directory)?;
            }
            SetWindowLongPtrW(window.0, GWLP_USERDATA, Rc::as_ptr(&state) as isize);
            Ok(Self {
                window,
                state,
                host,
                area,
            })
        }
    }
    fn show(&self) -> Result<()> {
        unsafe {
            SetWindowPos(
                self.window.0,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        Ok(())
    }

    fn prepare_badges(&self, next: Appearances) -> Result<Vec<(usize, Raster)>> {
        let model = self.state.model.borrow();
        self.host
            .badge_updates(&model.entries, model.profile.icon, next)
    }

    fn install_badges(&self, next: Appearances, updates: Vec<(usize, Raster)>) {
        self.host.set_badges(next);
        self.state.install_badge_rasters(self.window.0, updates);
    }
    fn hit_client(&self, p: POINT) -> bool {
        let mut result = 0;
        let coordinates = LPARAM(((p.x as u32 & 0xffff) | ((p.y as u32) << 16)) as isize);
        unsafe {
            SendMessageTimeoutW(
                self.window.0,
                WM_NCHITTEST,
                WPARAM(0),
                coordinates,
                SMTO_ABORTIFHUNG,
                100,
                Some(&mut result),
            )
            .0 != 0
                && result == HTCLIENT as usize
        }
    }
    fn hit_candidates(&self) -> Vec<(POINT, bool)> {
        let model = self.state.model.borrow();
        let to_screen = |p: Point| POINT {
            x: p.x + self.area.work.left,
            y: p.y + self.area.work.top,
        };
        let mut points: Vec<_> = model
            .visuals
            .iter()
            .filter_map(|v| {
                let r = v.icon;
                let point = Point {
                    x: (r.left + r.right) / 2,
                    y: (r.top + r.bottom) / 2,
                };
                (model.input.hit(&model.hit_layout(), point) == Some(v.item.id))
                    .then_some((to_screen(point), true))
            })
            .filter(|(p, _)| point_in(self.area.work, *p))
            .collect();
        let bound = model.profile.grid.bounds;
        for y in (12..bound.bottom).step_by(91) {
            for x in (12..bound.right).step_by(81) {
                let p = Point { x, y };
                if model.truly_blank(p) {
                    points.push((to_screen(p), false));
                }
            }
        }
        points
    }
}
impl Drop for DesktopLayer {
    fn drop(&mut self) {
        self.state.unbind_transfer();
    }
}
fn point_in(r: RECT, p: POINT) -> bool {
    (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
}

// No foreign process is sent a pointer. Status replies are a packed scalar.
unsafe extern "system" fn control(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_CLOSE => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            WM_COPYDATA => desktop_ipc::route(window, w, l),
            STATUS => LRESULT(GetWindowLongPtrW(window, GWLP_USERDATA)),
            _ => DefWindowProcW(window, message, w, l),
        }
    }
}

pub(super) fn desktop_control() -> Option<HWND> {
    let mut previous = None;
    loop {
        let controller =
            unsafe { FindWindowExW(Some(HWND_MESSAGE), previous, CONTROL, None) }.ok()?;
        if desktop_ipc::has_route(controller) {
            return Some(controller);
        }
        previous = Some(controller);
    }
}

pub(crate) fn status() -> Result<()> {
    let window = desktop_control()
        .or_else(|| unsafe { FindWindowExW(Some(HWND_MESSAGE), None, CONTROL, None) }.ok());
    let mut state = 0usize;
    let armed = takeover_recovery::is_armed();
    let responding = window.is_some_and(|window| unsafe {
        SendMessageTimeoutW(
            window,
            STATUS,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            800,
            Some(&mut state),
        )
        .0 != 0
    });
    let visible = NativeView::connect()
        .and_then(|v| v.handles())
        .ok()
        .map(|(_, icons)| raw_visible(icons));
    println!(
        "{}",
        json!({"active": armed && responding && state != 0 && visible == Some(false),
        "desktop_api":window.is_some_and(desktop_ipc::has_route), "native_icons_visible":visible,"watchdog_armed":armed,"responding":responding,
        "monitors":state & 31, "items": (state >> 5) & 8191,
        "all_children_accept_client_hit":state & (1 << 28) != 0, "product_tray":state & PRODUCT_TRAY != 0,
        "monitors_with_exposed_blank_hit":(state >> 18) & 31, "monitors_with_exposed_icon_hit":(state >> 23) & 31})
    );
    Ok(())
}
fn raw_visible(window: HWND) -> bool {
    unsafe { GetWindowLongPtrW(window, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0 }
}

#[derive(Default)]
struct CatalogueSync {
    // "User's Files" is a desktop namespace switch, but Explorer reports
    // its identity as a real, still-existing user profile directory.
    profile_folder: Option<PathBuf>,
    after_background: Option<Instant>,
    tentative_absence: Option<(Vec<PathBuf>, Instant)>,
    retry: Option<CatalogueRetry>,
}

struct CatalogueRetry {
    started: Instant,
    next: Instant,
    reason: String,
    prolonged: bool,
}

impl CatalogueSync {
    fn view_can_hide(&self, path: &Path, filesystem: bool) -> bool {
        !filesystem
            || self
                .profile_folder
                .as_ref()
                .is_some_and(|profile| profile.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
    }

    fn after_background(&mut self, now: Instant) {
        self.after_background = Some(now + Duration::from_millis(MENU_SETTLE_MS.into()));
        self.tentative_absence = None;
    }

    fn ready_to_read(&self, now: Instant) -> bool {
        self.after_background.is_none_or(|earliest| now >= earliest)
            && self.retry.as_ref().is_none_or(|retry| now >= retry.next)
    }

    fn defer(&mut self, now: Instant, reason: String, retained: usize) -> Result<()> {
        let retry = self.retry.get_or_insert_with(|| {
            eprintln!("desktop_catalogue_pending retained={retained} {reason}");
            CatalogueRetry {
                started: now,
                next: now,
                reason: reason.clone(),
                prolonged: false,
            }
        });
        if retry.reason != reason {
            eprintln!("desktop_catalogue_pending retained={retained} {reason}");
            retry.reason = reason;
        }
        if now.duration_since(retry.started) >= Duration::from_secs(18) {
            return Err(format!(
                "Explorer 目录连续未收敛，恢复原生桌面 retained={retained} {}",
                retry.reason
            )
            .into());
        }
        if !retry.prolonged && now.duration_since(retry.started) >= Duration::from_secs(6) {
            retry.prolonged = true;
            eprintln!(
                "desktop_catalogue_last_good retained={retained} {}",
                retry.reason
            );
        }
        retry.next = now
            + if retry.prolonged {
                Duration::from_secs(3)
            } else {
                Duration::from_millis(300)
            };
        Ok(())
    }

    fn finish(&mut self, now: Instant, count: usize) -> bool {
        if let Some(retry) = self.retry.take() {
            println!(
                "{}",
                json!({"event":"desktop_catalogue_recovered", "items":count, "wait_ms":now.duration_since(retry.started).as_millis()})
            );
        }
        self.tentative_absence = None;
        self.after_background.take().is_some()
    }

    fn catalogue_ready(
        &mut self,
        files: &[&Path],
        mut omissions: Vec<PathBuf>,
        now: Instant,
        mut classify: impl FnMut(&Path) -> MissingFile,
    ) -> bool {
        for &path in files {
            match classify(path) {
                MissingFile::Removed => {}
                MissingFile::Filtered => omissions.push(path.to_owned()),
                MissingFile::NotFiltered | MissingFile::Unconfirmed => {
                    self.tentative_absence = None;
                    return false;
                }
            }
        }
        if omissions.is_empty() {
            return true;
        }
        // View filtering is not deletion. Confirm the same omissions in
        // two complete reads separated in time, including virtual rows.
        omissions.sort_unstable();
        let Some((_, since)) = self
            .tentative_absence
            .as_ref()
            .filter(|(paths, _)| *paths == omissions)
        else {
            self.tentative_absence = Some((omissions, now));
            return false;
        };
        now.duration_since(*since) >= Duration::from_millis(600)
    }
}

fn filter_change_needs_scan(paths: &BTreeSet<PathBuf>, inventory: &Inventory) -> bool {
    if paths.is_empty() {
        return false;
    }
    let filters = ViewVisibility::current();
    let inventory = inventory.borrow();
    paths.iter().any(|path| {
        let in_view = inventory
            .iter()
            .any(|row| row.filesystem && &row.path == path);
        filter_membership_disagrees(in_view, filters.missing_file(path))
    })
}

fn filter_membership_disagrees(in_view: bool, file: MissingFile) -> bool {
    matches!(
        (in_view, file),
        (true, MissingFile::Removed | MissingFile::Filtered) | (false, MissingFile::NotFiltered)
    )
}

#[cfg(test)]
mod background_sync_tests {
    use super::*;

    #[test]
    fn users_files_can_leave_the_view_while_its_directory_still_exists() {
        let profile = PathBuf::from(r"C:\Users\Example");
        let sync = CatalogueSync {
            profile_folder: Some(profile.clone()),
            ..Default::default()
        };
        assert!(sync.view_can_hide(&profile, true));
        assert!(sync.view_can_hide(Path::new(shell::recycle_bin::PATH), false));
        assert!(!sync.view_can_hide(&profile.join("Desktop").join("notes.txt"), true));
    }

    #[test]
    fn refuses_partial_lists_but_converges_after_real_deletion_including_empty_desktop() {
        let now = Instant::now();
        let a = Path::new("a.lnk");
        let b = Path::new("b.lnk");
        let mut sync = CatalogueSync::default();
        assert!(!sync.catalogue_ready(&[a, b], vec![], now, |_| MissingFile::Unconfirmed));
        assert!(!sync.catalogue_ready(&[b], vec![], now, |_| MissingFile::Unconfirmed));
        assert!(sync.catalogue_ready(&[], vec![], now, |_| unreachable!()));
        assert!(sync.catalogue_ready(&[a, b], vec![], now, |_| MissingFile::Removed));
    }

    #[test]
    fn missing_virtual_rows_must_be_confirmed_and_a_partial_file_snapshot_resets_confirmation() {
        let now = Instant::now();
        let later = now + Duration::from_millis(750);
        let virtuals = vec![PathBuf::from("shell namespace A")];
        let mut sync = CatalogueSync::default();
        assert!(!sync.catalogue_ready(&[], virtuals.clone(), now, |_| unreachable!()));
        assert!(
            !sync.catalogue_ready(&[Path::new("b.lnk")], virtuals.clone(), later, |_| {
                MissingFile::Unconfirmed
            })
        );
        assert!(!sync.catalogue_ready(&[], virtuals.clone(), later, |_| unreachable!()));
        assert!(sync.catalogue_ready(
            &[],
            virtuals,
            later + Duration::from_secs(1),
            |_| unreachable!()
        ));
    }

    #[test]
    fn ordinary_refresh_cools_down_without_losing_the_last_good_state() -> Result<()> {
        let start = Instant::now();
        let mut sync = CatalogueSync::default();
        let reason = |hr| {
            CatalogueError::windows(
                "Item",
                Some(1),
                windows::core::Error::from_hresult(windows::core::HRESULT(hr as i32)),
            )
        };
        let Reconcile::Unsettled(first) = catalogue_failure(reason(0x8000000bu32), &mut sync)?
        else {
            panic!("a short view race is retryable outside the background menu");
        };
        sync.defer(start, first.clone(), 84)?;
        assert!(!sync.ready_to_read(start + Duration::from_millis(299)));
        assert!(sync.ready_to_read(start + Duration::from_millis(300)));
        let prolonged = start + Duration::from_secs(6);
        sync.defer(prolonged, first.clone(), 84)?;
        assert!(!sync.ready_to_read(prolonged + Duration::from_secs(2)));
        assert!(sync.ready_to_read(prolonged + Duration::from_secs(3)));
        assert!(
            sync.defer(start + Duration::from_secs(18), first, 84)
                .is_err()
        );
        assert!(!sync.finish(prolonged + Duration::from_secs(3), 86));
        assert!(sync.retry.is_none());
        assert!(catalogue_failure(reason(0x80010108u32), &mut sync).is_err()); // RPC_E_DISCONNECTED
        Ok(())
    }

    #[test]
    fn attribute_filter_converges_and_does_not_block_other_changes() -> Result<()> {
        use windows::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_SYSTEM, SetFileAttributesW,
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "desktop-view-filter-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir(&root)?;
        let a = root.join("A.txt");
        let original = root.join("Original.txt");
        let added = root.join("Added.txt");
        fs::write(&a, "a")?;
        fs::write(&original, "body")?;
        let files = ViewVisibility::from_shell_bits(0);
        let show_hidden = ViewVisibility::from_shell_bits(1);
        let classify = |path: &Path| files.missing_file(path);
        let now = Instant::now();
        let after_tick = now + Duration::from_millis(750);
        let hidden = after_tick + Duration::from_millis(750);
        let mut sync = CatalogueSync::default();
        assert!(!filter_membership_disagrees(true, classify(&a))); // an ordinary in-place write
        assert!(!sync.catalogue_ready(&[&a, &original], vec![], now, classify));
        unsafe {
            SetFileAttributesW(PCWSTR(shell::wide(&a).as_ptr()), FILE_ATTRIBUTE_HIDDEN)?;
        }
        assert_eq!(files.missing_file(&a), MissingFile::Filtered);
        assert!(filter_membership_disagrees(true, classify(&a)));
        assert!(!filter_membership_disagrees(false, classify(&a)));
        assert_eq!(show_hidden.missing_file(&a), MissingFile::NotFiltered);
        assert!(!sync.catalogue_ready(&[&a], vec![], after_tick, classify));
        // A genuinely filtered source must not excuse an extra omission.
        assert!(!sync.catalogue_ready(&[&a, &original], vec![], hidden, classify));
        fs::write(&added, "new")?;
        let accept = hidden + Duration::from_millis(750);
        assert!(!sync.catalogue_ready(&[&a], vec![], hidden, classify));
        assert!(sync.catalogue_ready(&[&a], vec![], accept, classify));
        sync.finish(accept, 2); // new view includes Original and Added
        fs::remove_file(&added)?;
        assert!(sync.catalogue_ready(&[&added], vec![], accept, classify));
        assert!(a.try_exists()?);
        unsafe {
            SetFileAttributesW(
                PCWSTR(shell::wide(&a).as_ptr()),
                FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM,
            )?;
        }
        assert_eq!(show_hidden.missing_file(&a), MissingFile::Filtered);
        assert_eq!(
            ViewVisibility::from_shell_bits(1 | (1 << 15)).missing_file(&a),
            MissingFile::NotFiltered
        );
        unsafe {
            SetFileAttributesW(PCWSTR(shell::wide(&a).as_ptr()), FILE_ATTRIBUTE_NORMAL)?;
        }
        assert_eq!(files.missing_file(&a), MissingFile::NotFiltered);
        assert!(filter_membership_disagrees(false, classify(&a)));
        assert!(sync.catalogue_ready(&[], vec![], accept, classify)); // view can include A again
        assert_eq!(fs::read(&a)?, b"a");
        fs::remove_file(&a)?;
        fs::remove_file(&original)?;
        fs::remove_dir(root)?;
        Ok(())
    }
}

#[derive(PartialEq, Eq)]
enum Reconcile {
    Same,
    Reloaded(Vec<(usize, PathBuf)>),
    Unsettled(String),
}

fn catalogue_failure(error: CatalogueError, sync: &mut CatalogueSync) -> Result<Reconcile> {
    if error.temporary() {
        sync.tentative_absence = None;
        return Ok(Reconcile::Unsettled(error.to_string()));
    }
    Err(error.into())
}

fn reconcile(
    native: &NativeView,
    inventory: &Inventory,
    layers: &[DesktopLayer],
    force_reload: bool,
    dirty: &BTreeSet<PathBuf>,
    sync: &mut CatalogueSync,
) -> Result<Reconcile> {
    let mut new = match native.catalogue() {
        Ok(items) => items,
        Err(error) => return catalogue_failure(error, sync),
    };
    if let Some(router) = layers
        .first()
        .and_then(|layer| layer.state.model.borrow().screens.clone())
    {
        router.project(
            &mut new,
            &layers.iter().map(|layer| layer.area).collect::<Vec<_>>(),
        );
    }
    let different = {
        let current = inventory.borrow();
        preserve_confirmed_renames(&current, &mut new, std::time::Instant::now());
        // DefView rebuilds asynchronously on both explicit Refresh and
        // ordinary Shell/file events. Apply the same continuity rule to both.
        // Disk presence and view membership are separate. An unexplained
        // absence can be a short scan; a known Explorer filter may converge.
        {
            let incoming: BTreeSet<_> = new.iter().map(|r| r.path.as_path()).collect();
            if incoming.len() != new.len() {
                sync.tentative_absence = None;
                return Ok(Reconcile::Unsettled(
                    "stage=catalogue-identity/duplicate-path".into(),
                ));
            }
            let (files, virtual_rows): (Vec<_>, Vec<_>) = current
                .iter()
                .filter(|row| !incoming.contains(row.path.as_path()))
                .partition(|row| !sync.view_can_hide(&row.path, row.filesystem));
            let files: Vec<_> = files.into_iter().map(|row| row.path.as_path()).collect();
            let virtual_paths: Vec<_> = virtual_rows
                .into_iter()
                .map(|row| row.path.clone())
                .collect();
            let missing_virtual = virtual_paths.len();
            let now = Instant::now();
            let filters = (!files.is_empty()).then(ViewVisibility::current);
            if !sync.catalogue_ready(&files, virtual_paths, now, |path| {
                filters.unwrap().missing_file(path)
            }) {
                return Ok(Reconcile::Unsettled(format!(
                    "stage=continuity missing_files={} missing_virtual={}",
                    files.len(),
                    missing_virtual
                )));
            }
        }
        force_reload
            || new.len() != current.len()
            || new.iter().zip(current.iter()).any(|(a, b)| {
                a.path != b.path
                    || a.name != b.name
                    || a.position != b.position
                    || a.folder != b.folder
                    || a.filesystem != b.filesystem
                    || (a.renamed.is_none() && b.renamed.is_some())
            })
    };
    let mut retained = Vec::new();
    if different {
        if new
            .iter()
            .any(|row| !layers.iter().any(|layer| layer.area.contains(row.position)))
        {
            return Err("桌面加入工作区外项目；恢复原生桌面".into());
        }
        // Use the candidate inventory only for preparation. Do not publish
        // changes to any screen if another one cannot project the same snapshot.
        let prepared = layers
            .iter()
            .enumerate()
            .map(|(index, layer)| {
                let model = layer.state.model.borrow();
                let mut reused = Vec::new();
                let mut ready = model.prepare_reload(|size, ids| {
                    layer.host.reconcile_entries(
                        &new,
                        size,
                        ids,
                        &model.entries,
                        dirty,
                        &mut reused,
                    )
                })?;
                if let Some(s) = &model.screens {
                    s.apply_arrival_pixels(&model, &mut ready)?;
                }
                retained.extend(reused.into_iter().map(|path| (index, path)));
                Ok::<_, Box<dyn std::error::Error>>(ready)
            })
            .collect::<Result<Vec<_>>>();
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error)
                if error
                    .downcast_ref::<organizer::ModelError>()
                    .is_some_and(|e| matches!(e, organizer::ModelError::DuplicateItem(_))) =>
            {
                return Ok(Reconcile::Unsettled(
                    "stage=catalogue-identity/duplicate".into(),
                ));
            }
            Err(error) => {
                if let Some(catalogue) = error.downcast_ref::<CatalogueError>()
                    && catalogue.temporary()
                {
                    return Ok(Reconcile::Unsettled(catalogue.to_string()));
                }
                if let Some(win) = error.downcast_ref::<windows::core::Error>() {
                    return Err(format!(
                        "桌面布局投影 stage=prepare-layers HRESULT=0x{:08X}",
                        win.code().0 as u32
                    )
                    .into());
                }
                return Err(error);
            }
        };
        for (layer, update) in layers.iter().zip(&prepared) {
            if layer.state.model.borrow().persist_reload(update).is_err() {
                return Ok(Reconcile::Unsettled("stage=persist-identity".into()));
            }
        }
        if let Some(s) = layers
            .first()
            .and_then(|l| l.state.model.borrow().screens.clone())
        {
            s.catalogue_committed(&new);
        }
        *inventory.borrow_mut() = new;
        for (layer, prepared) in layers.iter().zip(prepared) {
            layer.state.model.borrow_mut().commit_catalogue(prepared);
        }
        for layer in layers {
            unsafe {
                let _ = InvalidateRect(Some(layer.window.0), None, false);
            }
        }
    }
    Ok(if different {
        Reconcile::Reloaded(retained)
    } else {
        Reconcile::Same
    })
}

fn choose_badge(
    store: &Store,
    choices: Choices,
    control: Control,
    layers: &[DesktopLayer],
) -> Result<Choices> {
    let after = choices.toggled(control);
    let next = after.appearance();
    // Prepare every monitor before saving or changing any of them. Keep the
    // current frame and configuration if the change cannot be saved.
    let updates = layers
        .iter()
        .map(|layer| layer.prepare_badges(next))
        .collect::<Result<Vec<_>>>()?;
    store.save_change(choices, after)?;
    for (layer, rasters) in layers.iter().zip(updates) {
        layer.install_badges(next, rasters);
    }
    Ok(after)
}

#[test]
fn layout_follows_primary_monitor_regardless_of_enumeration_order() {
    let monitor = |left, top, right, bottom, dpi| {
        let rect = RECT {
            left,
            top,
            right,
            bottom,
        };
        (
            Area {
                work: rect,
                monitor: rect,
            },
            dpi,
        )
    };
    let main = monitor(0, 0, 2560, 1440, 144);
    let left = monitor(-1920, -201, 0, 879, 96);
    let above = monitor(0, -1080, 1920, 0, 120);
    assert_eq!(
        primary_layer_index(&[left, main, above], main.0.monitor).unwrap(),
        1
    );
    assert_eq!(primary_layer_index(&[main], main.0.monitor).unwrap(), 0);
    assert!(primary_layer_index(&[left, above], main.0.monitor).is_err());
}

fn primary_layer_index(areas: &[(Area, u32)], primary: RECT) -> Result<usize> {
    areas
        .iter()
        .position(|(area, _)| area.monitor == primary)
        .ok_or_else(|| "无法在桌面图层中找到主显示器".into())
}

pub(crate) fn run_live(preflight: bool, overrides: Overrides) -> Result<()> {
    if !preflight && takeover_recovery::is_armed() {
        return Err("已有接管会话。请先按 Ctrl+Alt+Shift+D 恢复原生桌面，再启动桌面绘制。".into());
    }
    let mut settings = (!preflight)
        .then(|| {
            let store = Store::for_user()?;
            let choices = store.load(overrides)?;
            Ok::<_, Box<dyn std::error::Error>>((store, choices))
        })
        .transpose()?;
    let appearance = settings.as_ref().map_or_else(
        || overrides.for_fixture(),
        |(_, choices)| choices.appearance(),
    );
    let native = Rc::new(NativeView::connect()?);
    let (parent, icons) = native.handles()?;
    if !raw_visible(icons) {
        return Err("原生桌面图标原本不可见；保留原状，不接管".into());
    }
    let areas = Area::all()?;
    if areas.len() > 31 {
        return Err("显示器数量超过本次接管限制".into());
    }
    let inventory: Inventory = Rc::new(RefCell::new(native.catalogue()?));
    if inventory
        .borrow()
        .iter()
        .any(|row| !areas.iter().any(|(area, _)| area.contains(row.position)))
    {
        return Err("存在不属于当前显示器的原生项目，不隐藏原图标".into());
    }
    let screens = if !preflight {
        let directory = crate::badge_settings::user_directory()?;
        let session = cross_screen::Screens::load(
            inventory.clone(),
            directory.join(cross_screen::SEATS_FILE),
            Some(&directory.join("screen-positions.json")),
        )?;
        session.project(
            &mut inventory.borrow_mut(),
            &areas.iter().map(|(area, _)| *area).collect::<Vec<_>>(),
        );
        Some(session)
    } else {
        None
    };
    unsafe {
        let control_class = Class::register(CONTROL, Some(control))?;
        let layer_class = Class::register(LAYER, Some(procedure))?;
        let controller = WindowHandle(CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CONTROL,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(control_class.1),
            None,
        )?);
        let explorer_background = (!preflight).then(|| {
            Rc::new(explorer::ExplorerBackground::new(
                controller.0,
                parent,
                icons,
            ))
        });
        let primary_layout = (!preflight)
            .then(|| {
                let primary = Area::current(HWND::default())?.monitor;
                let index = primary_layer_index(&areas, primary)?;
                // Explicit migration sources belong only to real attachment.
                let directory = crate::badge_settings::user_directory()?;
                let layout = LiveLayout {
                    file: directory.join(desktop_layout::LAYOUT_FILE),
                    legacy: directory.join(desktop_layout::LEGACY_FILE),
                };
                Ok::<_, Box<dyn std::error::Error>>((index, layout))
            })
            .transpose()?;
        let visibility = (!preflight).then(|| Rc::new(visibility::Session::default()));
        let mut layers = Vec::new();
        for (index, &(area, dpi)) in areas.iter().enumerate() {
            let layout_state = primary_layout
                .as_ref()
                .filter(|(owner, _)| *owner == index)
                .map(|(_, layout)| layout);
            let host = LiveHost::new(native.clone(), inventory.clone(), area)?
                .with_organizer_identity(layout_state.is_some())
                .with_controller(controller.0)
                .with_explorer_background(explorer_background.clone());
            host.set_badges(appearance);
            let layer = DesktopLayer::create(&layer_class, parent, host, area, dpi, layout_state)?;
            if let Some(visibility) = &visibility {
                layer
                    .state
                    .enable_visibility(layer.window.0, visibility.clone());
            }
            if let Some(screens) = &screens {
                screens.register(layer.window.0, &layer.state, layer.host.clone(), area);
            }
            layers.push(layer);
        }
        let item_count: usize = layers
            .iter()
            .map(|layer| {
                let model = layer.state.model.borrow();
                model.entries.len()
            })
            .sum();
        if item_count != inventory.borrow().len() {
            return Err("自绘项目数与真实桌面不一致，未接管".into());
        }
        let candidates: Vec<Vec<(POINT, bool)>> = layers
            .iter()
            .map(|layer| {
                layer
                    .hit_candidates()
                    .into_iter()
                    .filter(|(p, _)| WindowFromPoint(*p) == icons)
                    .collect()
            })
            .collect();
        if preflight {
            let placement = native.placement();
            println!(
                "{}",
                json!({"ready":true,"native_icons_visible":true,"monitors":areas.len(),"items":item_count,
                "wallpaper_drop_targets":layers.iter().filter(|l| l.state.transfer.borrow().as_ref().is_some_and(|r| r.wallpaper.is_some() && r.lease().valid())).count(),
                "work_areas":areas.iter().map(|(area,dpi)| json!({"bounds":[area.work.left,area.work.top,area.work.right,area.work.bottom],"dpi":dpi})).collect::<Vec<_>>(),
                "explorer_placement":{"auto_arrange":placement.auto_arrange,"align_to_grid":placement.align_to_grid},
                "exposed_samples":candidates.iter().map(Vec::len).collect::<Vec<_>>()})
            );
            return Ok(());
        }
        if takeover_recovery::is_armed() {
            return Err("已有接管会话；使用 --status-desktop 或 --restore-desktop".into());
        }
        let shell_inbox = desktop_changes::ShellInbox::attach(controller.0)?;
        let _shell = ShellChanges::desktop(controller.0)?;
        // A disabled namespace must not prevent ordinary desktop takeover.
        // Desktop-level item notifications and explicit refresh still apply.
        let _bin = ShellChanges::recycle_bin(controller.0)
            .inspect_err(|e| eprintln!("回收站内容通知不可用：{e}"))
            .ok();
        let mut files = FileChanges::new(controller.0)?;
        files.sync(&inventory.borrow());
        let mut recovery = Recovery::arm(icons, controller.0)?;
        // Keep a working restoration control before hiding Explorer.
        let tray = application::TrayOwner::register(controller.0)
            .map_err(|error| format!("无法添加通知区图标；保留原生桌面：{error}"))?;
        if !tray.ready() {
            return Err("通知区图标未就绪；保留原生桌面".into());
        }
        let mut settings_window = settings::Presenter::default();
        let folder_paths = || {
            layers
                .iter()
                .flat_map(|layer| layer.state.model.borrow().folder_paths())
                .collect::<Vec<_>>()
        };
        let mut folders = folder_icons::FolderIcons::new(controller.0);
        folders.sync(folder_paths());
        let live = (|| -> Result<()> {
            recovery.hide()?;
            for layer in &layers {
                layer.show()?;
            }
            let mut blanks = 0;
            let mut item_hits = 0;
            for (layer, points) in layers.iter().zip(&candidates) {
                // Ordinary apps may cover a whole monitor. Verify our own
                // child hit-test there without activating or moving the apps.
                let work = layer.area.work;
                let local_probe = POINT {
                    x: work.left + (work.right - work.left) / 2,
                    y: work.top + (work.bottom - work.top) / 2,
                };
                if !layer.hit_client(local_probe) {
                    return Err("桌面子层未接收工作区内的客户区命中；恢复原生图标".into());
                }
                let mut blank = false;
                let mut item = false;
                for &(p, is_item) in points {
                    if WindowFromPoint(p) != layer.window.0 || !layer.hit_client(p) {
                        return Err("桌面自绘层未收到原生露出点的物理命中；恢复原生图标".into());
                    }
                    if is_item {
                        item = true;
                    } else {
                        blank = true;
                    }
                }
                blanks += usize::from(blank);
                item_hits += usize::from(item);
            }
            let report_count = |items| {
                let encoded = layers.len() | (items << 5) | (blanks << 18) | (item_hits << 23);
                SetWindowLongPtrW(
                    controller.0,
                    GWLP_USERDATA,
                    (encoded | (1usize << 28) | PRODUCT_TRAY) as isize,
                );
            };
            if let Some((index, _)) = &primary_layout {
                desktop_ipc::set_route(controller.0, layers[*index].window.0)?;
                let mut model = layers[*index].state.model.borrow_mut();
                let mode = tray.placement();
                mode.set(model.geometry.desktop_mode);
                model.tray_placement = Some(mode);
            }
            report_count(item_count);
            if SetTimer(Some(controller.0), CHECK, 750, None) == 0 {
                return Err("接管健康检查未能启动".into());
            }
            println!(
                "{}",
                json!({"active":true,"monitors":areas.len(),"items":item_count,"all_children_accept_client_hit":true,"product_tray":true,
                "monitors_with_exposed_blank_hit":blanks,"monitors_with_exposed_icon_hit":item_hits,"native_icons_visible":false})
            );
            let mut message = MSG::default();
            let mut changes = Changes::default();
            let mut refresh_requested = false;
            let mut icon_review = icon_review::Review::new()?;
            let mut catalogue_sync = CatalogueSync {
                profile_folder: crate::desktop::known_folder_path(
                    &windows::Win32::UI::Shell::FOLDERID_Profile,
                )
                .ok(),
                ..Default::default()
            };
            loop {
                match GetMessageW(&mut message, None, 0, 0).0 {
                    -1 => return Err(windows::core::Error::from_thread().into()),
                    0 => {
                        return match message.wParam.0 {
                            0 => Ok(()),
                            2 => Err("通知区图标不可用，已恢复原生桌面".into()),
                            _ => Err("接管绘制已停止".into()),
                        };
                    }
                    _ => {
                        if message.hwnd == controller.0 && message.message == loose::ZOOM {
                            if let Some(owner) = &explorer_background {
                                owner.zoom(message.wParam, message.lParam)?;
                                if SetTimer(Some(controller.0), loose::ZOOM_SETTLE, 50, None) == 0 {
                                    return Err("无法同步原生图标大小".into());
                                }
                            }
                            continue;
                        }
                        if message.hwnd == controller.0
                            && message.message == WM_TIMER
                            && message.wParam.0 == loose::ZOOM_SETTLE
                        {
                            let _ = KillTimer(Some(controller.0), loose::ZOOM_SETTLE);
                            for layer in &layers {
                                layer.state.refresh_zoom(layer.window.0)?;
                            }
                            continue;
                        }
                        if message.hwnd == controller.0
                            && let Some((store, choices)) = &mut settings
                        {
                            match message.message {
                                application::SET_PLACEMENT => {
                                    if let Some((primary, _)) = &primary_layout {
                                        let mode = match message.wParam.0 {
                                            0 => organizer::DesktopPlacementMode::Grid,
                                            1 => organizer::DesktopPlacementMode::Free,
                                            _ => continue,
                                        };
                                        let layer = &layers[*primary];
                                        layer.state.organize(
                                            layer.window.0,
                                            desktop_layout::Intent::Commit(
                                                organizer::Command::SetDesktopPlacementMode {
                                                    mode,
                                                },
                                            ),
                                        );
                                    }
                                    continue;
                                }
                                settings::OPEN => {
                                    if let Err(error) = settings_window.show(
                                        tray.window(),
                                        controller.0,
                                        tray.icons(),
                                        choices.appearance(),
                                    ) {
                                        settings_window.error(tray.window(), &*error);
                                    }
                                    continue;
                                }
                                settings::SYSTEM_ICONS => {
                                    if let Err(error) = settings_window.open_system_icons() {
                                        settings_window.error(tray.window(), &*error);
                                    }
                                    continue;
                                }
                                settings::CHANGE => {
                                    if let Some(control) = settings::control(message.wParam) {
                                        match choose_badge(store, *choices, control, &layers) {
                                            Ok(next) => {
                                                *choices = next;
                                                settings_window.sync(choices.appearance());
                                            }
                                            Err(error) => {
                                                settings_window.error(tray.window(), &*error)
                                            }
                                        }
                                    }
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        if message.hwnd == controller.0 && message.message == desktop_changes::FILES
                        {
                            files.read(&mut changes);
                            continue;
                        }
                        if message.hwnd == controller.0 && message.message == folder_icons::CHANGED
                        {
                            folders.changed();
                            continue;
                        }
                        if message.hwnd == controller.0
                            && message.message == WM_TIMER
                            && message.wParam.0 == folder_icons::TIMER
                        {
                            let paths = folders.due();
                            for path in &paths {
                                icon_review.invalidate(path);
                            }
                            for layer in &layers {
                                layer.state.refresh_folder_paths(layer.window.0, &paths);
                            }
                            continue;
                        }
                        let controller_message = message.hwnd == controller.0;
                        let timer = |id| {
                            controller_message
                                && message.message == WM_TIMER
                                && message.wParam.0 == id
                        };
                        if timer(REVIEW_ICON) {
                            if !layers.iter().any(|layer| {
                                layer.state.busy.get() || layer.state.model.borrow().tracking()
                            }) && !explorer_background
                                .as_ref()
                                .is_some_and(|menu| menu.holding_catalogue())
                                && let Some(path) = icon_review.tick(&layers)?
                            {
                                changes.icons.insert(path);
                                refresh_requested = true;
                            }
                            if icon_review.idle() {
                                let _ = KillTimer(Some(controller.0), REVIEW_ICON);
                            }
                            continue;
                        }
                        let settled = timer(MENU_SETTLED);
                        if settled {
                            let _ = KillTimer(Some(controller.0), MENU_SETTLED);
                        }
                        let health = controller_message
                            && message.message == WM_TIMER
                            && message.wParam.0 == CHECK;
                        if health && let Some(result) = settings_window.system_icons_closed() {
                            refresh_requested = true;
                            if let Err(error) = result {
                                settings_window.error(tray.window(), &*error);
                            }
                        }
                        let completed =
                            controller_message && message.message == explorer::COMPLETED;
                        let menu_token = explorer::pending_token();
                        let background_returned = (completed || health)
                            && explorer_background
                                .as_ref()
                                .is_some_and(|menu| menu.take_refresh());
                        if background_returned {
                            if let (Some(s), Some(token)) = (&screens, menu_token) {
                                s.menu_returned(token);
                            }
                            catalogue_sync.after_background(Instant::now());
                            // Wake at the existing settle deadline instead of waiting
                            // up to another 750 ms for the next watchdog tick.
                            SetTimer(Some(controller.0), MENU_SETTLED, MENU_SETTLE_MS + 1, None);
                        }
                        let refresh = controller_message
                            && (message.message == REFRESH_MESSAGE || background_returned);
                        refresh_requested |= refresh;
                        if refresh || health || settled {
                            if !tray.ready() {
                                return Err("通知区图标不可用，已恢复原生桌面".into());
                            }
                            if !recovery.healthy()
                                || raw_visible(icons)
                                || Area::all().map_err(|error| {
                                    error.downcast_ref::<windows::core::Error>().map_or_else(
                                        || "无法检查显示器工作区 stage=health-monitor-areas".to_owned(),
                                        |win| format!("无法检查显示器工作区 stage=health-monitor-areas HRESULT=0x{:08X}", win.code().0 as u32),
                                    )
                                })? != areas
                                || layers.iter().any(|layer| {
                                    let mut rect = RECT::default();
                                    GetParent(layer.window.0).ok() != Some(parent)
                                        || !raw_visible(layer.window.0)
                                        || GetWindowRect(layer.window.0, &mut rect).is_err()
                                        || rect != layer.area.work
                                })
                            {
                                return Err("桌面宿主、工作区或守护发生变化；恢复原生桌面".into());
                            }
                            if !layers
                                .iter()
                                .any(|layer| layer.state.model.borrow().tracking())
                            {
                                if explorer_background
                                    .as_ref()
                                    .is_some_and(|menu| menu.holding_catalogue())
                                    || !catalogue_sync.ready_to_read(Instant::now())
                                {
                                    continue;
                                }
                                if let Some(s) = &screens {
                                    refresh_requested |=
                                        s.settle_arrivals(|| native.selected_file())?;
                                }
                                let force_reload = std::mem::take(&mut refresh_requested);
                                let mut outcome = Reconcile::Same;
                                shell_inbox.drain(&mut changes);
                                let batch = files.on_health_check(&mut changes, |pending| {
                                    if force_reload
                                        || pending.catalogue
                                        || filter_change_needs_scan(
                                            &pending.possible_filter_change,
                                            &inventory,
                                        )
                                        || inventory
                                            .borrow()
                                            .iter()
                                            .any(|row| row.renamed.is_some())
                                    {
                                        outcome = reconcile(
                                            &native,
                                            &inventory,
                                            &layers,
                                            force_reload,
                                            &pending.icons,
                                            &mut catalogue_sync,
                                        )?;
                                    } else {
                                        match native.item_count() {
                                            Ok(count) if count != inventory.borrow().len() => {
                                                outcome = reconcile(
                                                    &native,
                                                    &inventory,
                                                    &layers,
                                                    false,
                                                    &pending.icons,
                                                    &mut catalogue_sync,
                                                )?;
                                            }
                                            Ok(_) => {}
                                            Err(error) => {
                                                outcome =
                                                    catalogue_failure(error, &mut catalogue_sync)?
                                            }
                                        }
                                    }
                                    Ok(match &outcome {
                                        Reconcile::Unsettled(_) => None,
                                        _ => Some(matches!(outcome, Reconcile::Reloaded(_))),
                                    })
                                })?;
                                let Some(batch) = batch else {
                                    if let Reconcile::Unsettled(reason) = outcome {
                                        catalogue_sync.defer(
                                            Instant::now(),
                                            reason,
                                            inventory.borrow().len(),
                                        )?;
                                    }
                                    // Retry even when the watcher batch was empty.
                                    refresh_requested = true;
                                    continue;
                                };
                                let background_refreshed =
                                    catalogue_sync.finish(Instant::now(), inventory.borrow().len());
                                if let Reconcile::Reloaded(retained) = outcome {
                                    // A newer committed inventory replaces obsolete paths.
                                    // Read each retained image again, including on a menu
                                    // cancel: Explorer does not disclose its selected verb.
                                    icon_review.replace(retained);
                                    if !icon_review.idle()
                                        && SetTimer(Some(controller.0), REVIEW_ICON, 16, None) == 0
                                    {
                                        return Err("桌面图标复核定时器无法启动".into());
                                    }
                                }
                                if batch.reloaded {
                                    report_count(inventory.borrow().len());
                                    files.sync(&inventory.borrow());
                                    if background_refreshed {
                                        let (selected, rearranged) = layers.iter().fold(
                                            (0, 0),
                                            |(selected, rearranged), layer| {
                                                let model = layer.state.model.borrow();
                                                (
                                                    selected + model.input.selected().len(),
                                                    rearranged + model.reordered.len(),
                                                )
                                            },
                                        );
                                        println!(
                                            "{}",
                                            json!({"event":"explorer_background_sync","monitors":layers.len(),"items":inventory.borrow().len(),
                                            "selected_items":selected,"session_moved_items":rearranged})
                                        );
                                    }
                                }
                                if batch.reloaded || !batch.rebind.is_empty() {
                                    folders.sync_rebinding(folder_paths(), &batch.rebind);
                                }
                                if !batch.icons.is_empty() {
                                    let paths: Vec<_> = batch.icons.into_iter().collect();
                                    for path in &paths {
                                        icon_review.invalidate(path);
                                    }
                                    for layer in &layers {
                                        layer.state.refresh_item_paths(
                                            layer.window.0,
                                            &paths,
                                            |path, size| layer.host.item_icon(path, size),
                                        );
                                    }
                                }
                            }
                            continue;
                        }
                        if completed {
                            continue;
                        }
                        if !settings_window.route_keys(&message) {
                            let _ = TranslateMessage(&message);
                            DispatchMessageW(&message);
                        }
                    }
                }
            }
        })();
        SetWindowLongPtrW(controller.0, GWLP_USERDATA, 0);
        drop(files);
        drop(folders);
        drop(layers);
        drop(explorer_background);
        recovery.restore()?;
        live
    }
}

#[cfg(test)]
#[path = "cross_screen_ole_tests.rs"]
mod cross_screen_ole_tests;
