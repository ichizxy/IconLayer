//! Never derive authority from Shell titles. A private test may navigate only
//! a still-bound application menu, with a second check at dispatch.
use super::*;
use windows::Win32::System::Threading::GetCurrentProcessId;

pub(super) fn preview(hwnd: HWND) -> bool {
    let mut class = [0; 64];
    let mut pid = 0;
    unsafe {
        if GetWindowThreadProcessId(hwnd, Some(&mut pid)) != GetCurrentThreadId()
            || pid != GetCurrentProcessId()
            || !IsWindowVisible(hwnd).as_bool()
        {
            return false;
        }
        let n = GetClassNameW(hwnd, &mut class) as usize;
        class[..n]
            .iter()
            .copied()
            .eq("RustIconLayer.Preview".encode_utf16())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    id: u32,
    path: [Option<(u32, HMENU)>; 2],
    pos: u32,
}

const KNOWN: [(u32, Model); 4] = [
    (0x8200, Model::Refresh),
    (0x8201, Model::ByName),
    (0x8202, Model::ByType),
    (0x8217, Model::Layout(crate::model::LayoutAction::Visible)),
];

fn trusted(actions: &[(u32, Model)], action: Model) -> AppResult<u32> {
    if actions.len() != KNOWN.len() || !KNOWN.iter().all(|a| actions.contains(a)) {
        return Err("排列或刷新 ID 不唯一或映射错误".into());
    }
    KNOWN
        .iter()
        .find(|(id, a)| *id > LAST && *a == action)
        .map(|p| p.0)
        .ok_or_else(|| "检查只允许应用自有保留 ID".into())
}

fn row(menu: HMENU, pos: u32) -> AppResult<MENUITEMINFOW> {
    let mut item = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as _,
        fMask: MIIM_ID | MIIM_FTYPE | MIIM_STATE | MIIM_SUBMENU,
        ..Default::default()
    };
    unsafe { GetMenuItemInfoW(menu, pos, true, &mut item) }.map_err(error)?;
    Ok(item)
}

fn enabled(item: &MENUITEMINFOW) -> bool {
    item.fType.0 & (MFT_SEPARATOR | MFT_OWNERDRAW).0 == 0 && item.fState.0 & MFS_DISABLED.0 == 0
}

// Inspect *all* materialized branches, not only the highlighted one. A Shell
// extension can populate submenus after QueryContextMenu.
fn locate(root: HMENU, id: u32) -> AppResult<Target> {
    let mut seen = Vec::new();
    let mut pending = vec![(root, [None; 2], 0usize)];
    let mut found = None;
    let mut scanned = 0;
    while let Some((menu, path, depth)) = pending.pop() {
        let count = unsafe { GetMenuItemCount(Some(menu)) };
        if !(0..=4096 - scanned).contains(&count) || seen.contains(&menu) || depth > 16 {
            return Err("无法唯一枚举菜单树".into());
        }
        seen.push(menu);
        scanned += count;
        for pos in 0..count as u32 {
            let item = row(menu, pos)?;
            if item.wID == id {
                if !enabled(&item)
                    || !item.hSubMenu.is_invalid()
                    || found.is_some()
                    || depth != 1 + usize::from(id != KNOWN[0].0)
                {
                    return Err("原生目标 ID 冲突、层级异常或不可用".into());
                }
                found = Some(Target { id, path, pos });
            }
            if !item.hSubMenu.is_invalid() {
                let mut next = path;
                if depth < next.len() {
                    next[depth] = Some((pos, item.hSubMenu));
                }
                pending.push((item.hSubMenu, next, depth + 1));
            }
        }
    }
    let target = found.ok_or("原生菜单缺少应用操作")?;
    let mut menu = root;
    for (pos, child) in target.path.into_iter().flatten() {
        if !enabled(&row(menu, pos)?) {
            return Err("桌面管理或排列菜单不可用".into());
        }
        menu = child;
    }
    Ok(target)
}

#[derive(Default)]
pub(super) struct Tracker {
    root: Cell<HMENU>,
    target: Cell<Option<Target>>,
    selected: Cell<Option<(HMENU, u32, bool)>>,
    timer: Cell<usize>,
    start: Cell<Option<Instant>>,
    busy: Cell<bool>,
    home: Cell<bool>,
    expanded: Cell<usize>,
    confirmed: Cell<bool>,
    complete: Cell<bool>,
    failure: RefCell<Option<String>>,
}

thread_local! {
    static NEXT: Cell<usize> = const { Cell::new(0x5730) };
}

unsafe extern "system" fn tick(owner: HWND, _: u32, id: usize, _: u32) {
    let Some(t) = current().filter(|r| r.owner == owner && r.tracker.timer.get() == id) else {
        return;
    };
    let tracker = &t.tracker;
    if tracker.busy.replace(true) {
        return;
    }
    if let Err(e) = tracker.step(owner) {
        t.failed.set(true);
        tracker.failure.replace(Some(e));
        unsafe {
            let _ = EndMenu();
        }
    }
    tracker.busy.set(false);
}

fn key(owner: HWND, key: VIRTUAL_KEY) -> AppResult<()> {
    unsafe { PostMessageW(Some(owner), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(1)) }
        .map_err(error)
}

impl Tracker {
    pub(super) fn begin(
        &self,
        owner: HWND,
        root: HMENU,
        action: Option<Model>,
        actions: &[(u32, Model)],
    ) -> AppResult<()> {
        if !preview(owner)
            || !windows().is_empty()
            || self.start.get().is_some()
            || !unsafe { IsMenu(root) }.as_bool()
        {
            return Err("不是独占的隔离菜单".into());
        }
        if let Some(a) = action {
            self.target.set(Some(locate(root, trusted(actions, a)?)?));
        }
        self.start.set(Some(Instant::now()));
        self.root.set(root);
        let id = NEXT.replace(NEXT.get() + 1);
        if unsafe { SetTimer(Some(owner), id, 60, Some(tick)) } == 0 {
            return Err("无法监测原生集成菜单".into());
        }
        self.timer.set(id);
        Ok(())
    }

    pub(super) fn selected(&self, w: WPARAM, l: LPARAM) {
        self.selected.set(Some((
            HMENU(l.0 as _),
            w.0 as u32 & 0xffff,
            (w.0 >> 16) as u32 & MF_POPUP.0 != 0,
        )));
    }

    fn bound_menu(&self, menus: &[HMENU]) -> AppResult<HMENU> {
        let root = self.root.get();
        let depth = self.expanded.get();
        if !menus.contains(&root) || menus.len() != 1 + depth {
            return Err("实际弹窗与输入菜单不匹配".into());
        }
        let Some(t) = self.target.get() else {
            return if depth == 0 {
                Ok(root)
            } else {
                Err("取消前出现意外子菜单".into())
            };
        };
        // locate rejects repeated handles, so matching every distinct ancestor
        // and the exact window count also rules out duplicate popup bindings.
        if locate(root, t.id)? != t {
            return Err("原生目标在弹出后已变化".into());
        }
        let mut menu = root;
        for level in 0..depth {
            let Some(Some((_, child))) = t.path.get(level) else {
                return Err("实际展开层级超出目标路径".into());
            };
            if !menus.contains(child) {
                return Err("实际展开的不是应用管理菜单".into());
            }
            menu = *child;
        }
        Ok(menu)
    }

    fn step(&self, owner: HWND) -> AppResult<()> {
        if self
            .start
            .get()
            .is_none_or(|s| s.elapsed() > Duration::from_secs(5))
            || !preview(owner)
        {
            return Err("原生集成菜单超时或预览失效".into());
        }
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as _,
            ..Default::default()
        };
        unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut gui) }.map_err(error)?;
        if !gui.flags.contains(GUI_INMENUMODE) || self.confirmed.get() {
            return Ok(());
        }
        if gui.hwndMenuOwner != owner {
            return Err("原生菜单不属于预览".into());
        }
        let menus = windows()
            .into_iter()
            .map(inspect::popup_handle)
            .collect::<Option<Vec<_>>>()
            .ok_or("原生窗口未绑定菜单")?;
        if menus.is_empty() {
            return Ok(());
        }
        let menu = self.bound_menu(&menus)?;
        let Some(t) = self.target.get() else {
            unsafe { EndMenu() }.map_err(error)?;
            self.confirmed.set(true);
            return Ok(());
        };
        let depth = self.expanded.get();
        let (pos, id, popup) = match t.path.get(depth).copied().flatten() {
            Some((pos, _)) => (pos, pos, true),
            None => (t.pos, t.id, false),
        };
        if !self.home.replace(true) {
            return key(owner, VK_HOME);
        }
        if self.selected.get() != Some((menu, id, popup)) {
            return key(owner, VK_DOWN);
        }
        let active = row(menu, pos)?;
        if !enabled(&active) || !active.fState.contains(MFS_HILITE) {
            return Err("WM_MENUSELECT 与活动行不符".into());
        }
        if popup {
            self.expanded.set(depth + 1);
            self.home.set(false);
            key(owner, VK_RIGHT)
        } else {
            self.confirmed.set(true);
            key(owner, VK_RETURN)
        }
    }

    pub(super) fn stop(&self, owner: HWND) -> AppResult<()> {
        let id = self.timer.take();
        if id != 0 {
            unsafe { KillTimer(Some(owner), id) }.map_err(error)?;
        }
        Ok(())
    }

    pub(super) fn end(&self, owner: HWND, id: u32) -> AppResult<()> {
        self.stop(owner)?;
        if let Some(e) = self.failure.take() {
            return Err(e);
        }
        if !self.confirmed.get()
            || self.complete.get()
            || !windows().is_empty()
            || self.target.get().map_or(0, |t| t.id) != id
        {
            return Err("原生返回 ID、取消或弹窗销毁与预期不符".into());
        }
        self.complete.set(true);
        println!(
            r#"{{"integration":"native","bound":true,"id":{id},"submenu":{},"end_menu":{}}}"#,
            self.expanded.get() != 0,
            id == 0
        );
        Ok(())
    }

    pub(super) fn finished(&self) -> bool {
        self.complete.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> (Popup, HMENU) {
        unsafe {
            let root = Popup(CreatePopupMenu().unwrap());
            let child = Popup(CreatePopupMenu().unwrap());
            AppendMenuW(
                child.0,
                MF_STRING,
                KNOWN[0].0 as usize,
                windows::core::w!("刷新"),
            )
            .unwrap();
            AppendMenuW(
                root.0,
                MF_POPUP,
                child.0.0 as usize,
                windows::core::w!("管理"),
            )
            .unwrap();
            let handle = child.0;
            std::mem::forget(child); // root owns the attached submenu
            (root, handle)
        }
    }

    #[test]
    fn only_the_live_input_tree_can_cancel_or_select() {
        let (root, child) = tree();
        let (other, sibling) = tree();
        let tracker = Tracker::default();
        tracker.root.set(root.0);
        assert_eq!(tracker.bound_menu(&[root.0]), Ok(root.0));
        assert!(tracker.bound_menu(&[other.0]).is_err());
        assert!(tracker.bound_menu(&[root.0, child]).is_err());

        let id = KNOWN[0].0;
        tracker.target.set(Some(locate(root.0, id).unwrap()));
        assert_eq!(tracker.bound_menu(&[root.0]), Ok(root.0));
        tracker.expanded.set(1);
        assert_eq!(tracker.bound_menu(&[child, root.0]), Ok(child));
        for menus in [&[other.0, child], &[root.0, sibling], &[root.0, root.0]] {
            assert!(tracker.bound_menu(menus).is_err());
        }
        assert!(tracker.bound_menu(&[root.0]).is_err());
        assert!(tracker.bound_menu(&[root.0, child, sibling]).is_err());
        unsafe {
            AppendMenuW(child, MF_STRING, id as usize, windows::core::w!("刷新")).unwrap();
            assert!(tracker.bound_menu(&[root.0, child]).is_err());
            RemoveMenu(child, 1, MF_BYPOSITION).unwrap();
            RemoveMenu(child, 0, MF_BYPOSITION).unwrap();
        }
        assert!(tracker.bound_menu(&[root.0, child]).is_err());
    }

    #[test]
    fn only_reserved_application_ids() {
        for (id, action) in KNOWN {
            assert_eq!(trusted(&KNOWN, action), Ok(id));
            let mut altered = KNOWN;
            altered[2] = (LAST, Model::ByType);
            assert!(trusted(&altered, action).is_err());
            altered[2] = KNOWN[1];
            assert!(trusted(&altered, action).is_err());
        }
    }
}
