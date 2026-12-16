//! Native MTA client. Scope subscriptions and searches to the single announced
//! preview. The dense test checks a point only on that private HWND, after
//! confirming ownership; never inspect global focus or the UIA desktop root.
use super::*;
use std::{
    collections::BTreeMap,
    ffi::c_void,
    mem::ManuallyDrop,
    sync::{Arc, Mutex},
};
use windows::{
    Win32::{
        System::{Com::*, Variant::VARIANT},
        UI::Accessibility::*,
    },
    core::{BSTR, HRESULT, Interface, Ref, implement},
};

type Counts = Arc<Mutex<BTreeMap<i32, usize>>>;
const STRUCTURE: i32 = -1;

// Same IID and ABI as IUIAutomationPropertyChangedEventHandler. In 0.62.2
// its generated implementation trampoline drops the by-value [in] VARIANT
// after calling the Rust method. UIA owns that argument: clearing it here
// would free the caller's BSTR (name) or SAFEARRAY (bounds) a second time.
#[windows_core::interface("40cd37d4-c756-4b0c-8c6f-bddfeeb13b50")]
unsafe trait IBorrowedPropertyChange: windows_core::IUnknown {
    fn changed(
        &self,
        sender: *mut c_void,
        key: UIA_PROPERTY_ID,
        value: ManuallyDrop<VARIANT>,
    ) -> HRESULT;
}

#[implement(IBorrowedPropertyChange, IUIAutomationStructureChangedEventHandler)]
struct Listener(Counts);

impl Listener_Impl {
    fn count(&self, key: i32) {
        if let Ok(mut counts) = self.0.lock() {
            *counts.entry(key).or_default() += 1;
        }
    }
}
impl IBorrowedPropertyChange_Impl for Listener_Impl {
    unsafe fn changed(
        &self,
        _: *mut c_void,
        key: UIA_PROPERTY_ID,
        _: ManuallyDrop<VARIANT>,
    ) -> HRESULT {
        self.count(key.0);
        S_OK
    }
}
impl IUIAutomationStructureChangedEventHandler_Impl for Listener_Impl {
    fn HandleStructureChangedEvent(
        &self,
        _: Ref<'_, IUIAutomationElement>,
        _: StructureChangeType,
        _: *const SAFEARRAY,
    ) -> windows::core::Result<()> {
        self.count(STRUCTURE);
        Ok(())
    }
}

fn com(err: windows::core::Error) -> String {
    format!("COM HRESULT {:08x}", err.code().0)
}

fn count(events: &Counts, key: i32) -> usize {
    events
        .lock()
        .ok()
        .and_then(|m| m.get(&key).copied())
        .unwrap_or_default()
}

fn event(events: &Counts, key: i32, before: usize) -> AppResult<()> {
    let end = Instant::now() + Duration::from_millis(900);
    while count(events, key) <= before && Instant::now() < end {
        thread::sleep(Duration::from_millis(5));
    }
    let actual = count(events, key);
    println!(r#"{{"access":"event","id":{key},"expected_gt":{before},"actual":{actual}}}"#);
    verify!(actual > before);
    Ok(())
}

struct Target {
    pid: u32,
    hwnd: HWND,
    rows: String,
}
fn target(root: &Path, name: &str, class: &str, owner: Option<&Target>) -> AppResult<Target> {
    let end = Instant::now() + Duration::from_secs(4);
    while !root.join(format!("{name}.ready")).is_file() {
        if Instant::now() > end {
            return Err(format!("host timeout {name}"));
        }
        thread::sleep(Duration::from_millis(4));
    }
    let rows = fs::read_to_string(root.join(name)).map_err(io)?;
    let mut words = rows.split_whitespace();
    let pid = words
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or("missing PID")?;
    let raw = words
        .next()
        .and_then(|v| v.parse::<usize>().ok())
        .ok_or("missing HWND")?;
    let hwnd = HWND(raw as _);
    let mut actual = 0;
    let mut buf = [0u16; 64];
    unsafe {
        verify!(
            pid != std::process::id()
                && GetWindowThreadProcessId(hwnd, Some(&mut actual)) != 0
                && actual == pid
        );
        let n = GetClassNameW(hwnd, &mut buf);
        let found = String::from_utf16_lossy(&buf[..n as usize]);
        verify!(
            found.eq_ignore_ascii_case(class)
                || (class == "RustIconLayer.Menu"
                    && found.eq_ignore_ascii_case("RustIconLayer.Menu.Flat"))
        );
        if let Some(host) = owner {
            verify!(pid == host.pid);
            if class == "RustIconLayer.Preview" {
                verify!(hwnd == host.hwnd);
            } else {
                verify!(GetWindow(hwnd, GW_OWNER).map_err(com)? == host.hwnd);
            }
        }
    }
    Ok(Target { pid, hwnd, rows })
}

type Elements = BTreeMap<String, IUIAutomationElement>;

struct Reader {
    app: IUIAutomation,
    desktop: IUIAutomationElement,
    list: IUIAutomationSelectionPattern,
    filter: IUIAutomationCondition,
    events: Counts,
}
impl Reader {
    fn new(owner: &Target) -> AppResult<Self> {
        unsafe {
            let app: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(com)?;
            stage("client", "initialized");
            let desktop = app.ElementFromHandle(owner.hwnd).map_err(com)?;
            let ty = desktop.CurrentControlType().map_err(com)?;
            println!(
                r#"{{"access":"root","pid":{},"control":{},"expected":50008}}"#,
                std::process::id(),
                ty.0
            );
            verify!(desktop.CurrentProcessId().map_err(com)? as u32 == owner.pid);
            verify!(ty == UIA_ListControlTypeId && desktop.CurrentName().map_err(com)? == "桌面");
            let rect = desktop.CurrentBoundingRectangle().map_err(com)?;
            verify!(
                rect.left < rect.right
                    && rect.top < rect.bottom
                    && desktop.CurrentIsEnabled().map_err(com)?.as_bool()
            );
            let list: IUIAutomationSelectionPattern = desktop
                .GetCurrentPatternAs(UIA_SelectionPatternId)
                .map_err(com)?;
            verify!(list.CurrentCanSelectMultiple().map_err(com)?.as_bool());
            let filter = app
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &UIA_ListItemControlTypeId.0.into(),
                )
                .map_err(com)?;
            let events = Counts::default();
            let structure: IUIAutomationStructureChangedEventHandler =
                Listener(events.clone()).into();
            let listener: IUIAutomationPropertyChangedEventHandler =
                structure.cast().map_err(com)?;
            app.AddPropertyChangedEventHandlerNativeArray(
                &desktop,
                TreeScope_Subtree,
                None,
                &listener,
                &[
                    UIA_NamePropertyId,
                    UIA_BoundingRectanglePropertyId,
                    UIA_SelectionItemIsSelectedPropertyId,
                    UIA_HasKeyboardFocusPropertyId,
                ],
            )
            .map_err(com)?;
            app.AddStructureChangedEventHandler(&desktop, TreeScope_Subtree, None, &structure)
                .map_err(com)?;
            stage("client", "subscribed");
            Ok(Self {
                app,
                desktop,
                list,
                filter,
                events,
            })
        }
    }
    fn tree(&self, target: &Target) -> AppResult<Elements> {
        let mut items = Elements::new();
        unsafe {
            let children = self
                .desktop
                .FindAll(TreeScope_Children, &self.filter)
                .map_err(com)?;
            let n = children.Length().map_err(com)?;
            println!(
                r#"{{"access":"items","expected":{},"actual":{n}}}"#,
                target.rows.lines().count() - 1
            );
            verify!(n as usize + 1 == target.rows.lines().count());
            let mut chosen = BTreeSet::new();
            for i in 0..n {
                let child = children.GetElement(i).map_err(com)?;
                verify!(child.CurrentProcessId().map_err(com)? as u32 == target.pid);
                let name = child.CurrentName().map_err(com)?.to_string();
                let rect = child.CurrentBoundingRectangle().map_err(com)?;
                let sel = pattern(&child)?.CurrentIsSelected().map_err(com)?.as_bool();
                let focus = child.CurrentHasKeyboardFocus().map_err(com)?.as_bool();
                let actual = [
                    rect.left,
                    rect.top,
                    rect.right,
                    rect.bottom,
                    focus as i32,
                    sel as i32,
                ];
                let expected = target
                    .rows
                    .lines()
                    .skip(1)
                    .find_map(|line| {
                        let mut words = line.split_whitespace();
                        if words.next() != Some(&name) {
                            return None;
                        }
                        words
                            .map(str::parse::<i32>)
                            .collect::<Result<Vec<_>, _>>()
                            .ok()
                    })
                    .ok_or("unrecognized accessible item")?;
                println!(
                    r#"{{"access":"item","index":{i},"expected_xyxy_focus_selection":{expected:?},"actual":{actual:?}}}"#
                );
                verify!(
                    actual.as_slice() == expected
                        && child.CurrentIsEnabled().map_err(com)?.as_bool()
                );
                let _: IUIAutomationInvokePattern = child
                    .GetCurrentPatternAs(UIA_InvokePatternId)
                    .map_err(com)?;
                if sel {
                    chosen.insert(name.clone());
                }
                verify!(items.insert(name, child).is_none());
            }
            self.selection(chosen)?;
        }
        Ok(items)
    }
    fn selection(&self, expected: BTreeSet<String>) -> AppResult<()> {
        unsafe {
            let selection = self.list.GetCurrentSelection().map_err(com)?;
            let n = selection.Length().map_err(com)?;
            let mut actual = BTreeSet::new();
            for i in 0..n {
                actual.insert(
                    selection
                        .GetElement(i)
                        .map_err(com)?
                        .CurrentName()
                        .map_err(com)?
                        .to_string(),
                );
            }
            verify!(n as usize == expected.len() && actual == expected);
        }
        Ok(())
    }
    fn edit(&self, target: &Target) -> AppResult<()> {
        unsafe {
            let editor = self.app.ElementFromHandle(target.hwnd).map_err(com)?;
            verify!(editor.CurrentControlType().map_err(com)? == UIA_EditControlTypeId);
            // The inbox EDIT provider can report no foreground keyboard
            // focus on a non-input desktop. Never query global focus: verify
            // the *owner thread's* focus independently across the process
            // boundary, and record both observations.
            let uia_focus = editor.CurrentHasKeyboardFocus().map_err(com)?.as_bool();
            let mut pid = 0;
            let tid = GetWindowThreadProcessId(target.hwnd, Some(&mut pid));
            verify!(tid != 0 && pid == target.pid);
            let mut gui = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            GetGUIThreadInfo(tid, &mut gui).map_err(com)?;
            let focus = gui.hwndFocus == target.hwnd;
            println!(
                r#"{{"access":"native_edit_focus","expected_owner_thread_focus":true,"owner_thread_focus":{focus},"uia_has_keyboard_focus":{uia_focus}}}"#
            );
            verify!(focus);
            let value: IUIAutomationValuePattern = editor
                .GetCurrentPatternAs(UIA_ValuePatternId)
                .map_err(com)?;
            verify!(FILES.contains(&value.CurrentValue().map_err(com)?.to_string().as_str()));
            value.SetValue(&BSTR::from(NEW)).map_err(com)?;
            verify!(value.CurrentValue().map_err(com)? == NEW);
        }
        Ok(())
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        unsafe {
            let _ = self.app.RemoveAllEventHandlers();
        }
    }
}

fn pattern(element: &IUIAutomationElement) -> AppResult<IUIAutomationSelectionItemPattern> {
    unsafe { element.GetCurrentPatternAs(UIA_SelectionItemPatternId) }.map_err(com)
}
fn menu(target: &Target) -> AppResult<()> {
    unsafe {
        let mut ptr = std::ptr::null_mut();
        AccessibleObjectFromWindow(
            target.hwnd,
            OBJID_CLIENT.0 as u32,
            &IAccessible::IID,
            &mut ptr,
        )
        .map_err(com)?;
        verify!(!ptr.is_null());
        let menu = IAccessible::from_raw(ptr);
        let n = menu.accChildCount().map_err(com)?;
        let mut named = 0;
        for i in 1..=n {
            let role = menu.get_accRole(&i.into()).map_err(com)?;
            if i32::try_from(&role).map_err(com)? as u32 == ROLE_SYSTEM_MENUITEM {
                verify!(!menu.get_accName(&i.into()).map_err(com)?.is_empty());
                named += 1;
            }
        }
        println!(r#"{{"access":"menu","expected":"named menu items","actual":{named}}}"#);
        verify!(named > 0);
    }
    Ok(())
}

fn done(root: &Path, tag: &str, expected: &str) -> AppResult<()> {
    println!(
        r#"{{"access":"{tag}","status":"pass","expected":"{expected}","actual":"matched","evidence":"{tag}"}}"#
    );
    write(&root.join(format!("{tag}.done")), "")
}

fn unavailable<T>(operation: &str, result: windows::core::Result<T>) -> AppResult<()> {
    let code = result.err().map_or(0, |e| e.code().0 as u32);
    println!(
        r#"{{"access":"stale","operation":"{operation}","expected":"80040201","actual":"{code:08x}"}}"#
    );
    verify!(code == UIA_E_ELEMENTNOTAVAILABLE);
    Ok(())
}

fn exercise(root: &Path) -> AppResult<()> {
    let class = "RustIconLayer.Preview";
    let host = target(root, "initial", class, None)?;
    let reader = Reader::new(&host)?;
    let events = &reader.events;
    let first = reader.tree(&host)?;
    verify!(first.len() == FILES.len());
    let alpha = first.get(FILES[0]).ok_or("missing first item")?;
    let beta = first.get(FILES[1]).ok_or("missing second item")?;
    unsafe {
        pattern(alpha)?.Select().map_err(com)?;
        pattern(beta)?.AddToSelection().map_err(com)?;
        reader.selection(BTreeSet::from([FILES[0].into(), FILES[1].into()]))?;
        pattern(alpha)?.RemoveFromSelection().map_err(com)?;
        beta.SetFocus().map_err(com)?;
        reader.selection(BTreeSet::from([FILES[1].into()]))?;
        verify!(beta.CurrentHasKeyboardFocus().map_err(com)?.as_bool());
    }
    event(events, UIA_SelectionItemIsSelectedPropertyId.0, 0)?;
    event(events, UIA_HasKeyboardFocusPropertyId.0, 0)?;
    done(
        root,
        "initial",
        "native UIA List + ListItems; Select/Add/Remove/SetFocus",
    )?;

    let tree = |tag| reader.tree(&target(root, tag, class, Some(&host))?);
    let cross = tree("cross")?;
    let focused = cross
        .values()
        .find(|item| unsafe { item.CurrentHasKeyboardFocus() }.is_ok_and(|f| f.as_bool()))
        .ok_or("missing secondary focus")?;
    done(
        root,
        "cross",
        "Home and Shift+End across simulated screens; all selected",
    )?;
    reader.edit(&target(root, "editor", "Edit", Some(&host))?)?;
    done(root, "editor", "focused native EDIT; Chinese UIA value")?;
    let renamed = tree("renamed")?;
    let chinese = renamed.get(NEW).ok_or("missing renamed item")?;
    unsafe {
        verify!(
            reader
                .app
                .CompareElements(focused, chinese)
                .map_err(com)?
                .as_bool()
        );
        verify!(focused.CurrentName().map_err(com)? == NEW);
    }
    event(events, UIA_NamePropertyId.0, 0)?;
    done(
        root,
        "renamed",
        "file identity, new UIA name, retained focused element",
    )?;
    menu(&target(root, "menu", "RustIconLayer.Menu", Some(&host))?)?;
    let moves = count(events, UIA_BoundingRectanglePropertyId.0);
    done(root, "menu", "external MSAA named rows")?;
    tree("reflow")?;
    event(events, UIA_BoundingRectanglePropertyId.0, moves)?;
    let mut prior = count(events, STRUCTURE);
    done(root, "reflow", "new physical bounds after DPI reflow")?;

    let added = tree("added")?;
    let extra = added.get(ADDED).ok_or("missing added item")?;
    // Cache identity while live. CompareElements itself asks the stale
    // provider for its runtime ID and fails with UIA_E_ELEMENTNOTAVAILABLE.
    let old_id = unsafe { extra.CurrentAutomationId() }.map_err(com)?;
    verify!(!old_id.is_empty());
    let stale = pattern(extra)?;
    let invoke: IUIAutomationInvokePattern =
        unsafe { extra.GetCurrentPatternAs(UIA_InvokePatternId) }.map_err(com)?;
    event(events, STRUCTURE, prior)?;
    prior = count(events, STRUCTURE);
    done(root, "added", "new file and structure event")?;
    let replaced = tree("replaced")?;
    let fresh = replaced.get(ADDED).ok_or("missing replacement")?;
    unsafe {
        let replacement_id = fresh.CurrentAutomationId().map_err(com)?;
        verify!(!replacement_id.is_empty() && old_id != replacement_id);
        unavailable("read", extra.CurrentName())?;
        unavailable("select", stale.Select())?;
        unavailable("invoke", invoke.Invoke())?;
    }
    event(events, STRUCTURE, prior)?;
    prior = count(events, STRUCTURE);
    done(
        root,
        "replaced",
        "namesake gets new ID; old read, Select and Invoke rejected",
    )?;
    let removed = tree("removed")?;
    verify!(!removed.contains_key(ADDED));
    unavailable("removed", unsafe { fresh.CurrentName() })?;
    event(events, STRUCTURE, prior)?;
    done(
        root,
        "removed",
        "old element invalid, no ghost item, retained selection",
    )?;
    let added = tree("available")?;
    let mut new_items = added
        .iter()
        .filter(|(name, _)| !removed.contains_key(*name));
    let (name, witness) = new_items.next().ok_or("missing witness link")?;
    verify!(new_items.next().is_none() && matches!(name.as_str(), "见证" | "见证.lnk"));
    unsafe {
        let open: IUIAutomationInvokePattern = witness
            .GetCurrentPatternAs(UIA_InvokePatternId)
            .map_err(com)?;
        let selection = pattern(witness)?;
        // Retain both patterns while enabled. A fresh ElementFromHandle call
        // could mask a missing notification by refreshing the provider.
        let enabled = Counts::default();
        let listener: IBorrowedPropertyChange = Listener(enabled.clone()).into();
        let listener: IUIAutomationPropertyChangedEventHandler = listener.cast().map_err(com)?;
        let key = UIA_IsEnabledPropertyId;
        reader
            .app
            .AddPropertyChangedEventHandlerNativeArray(
                witness,
                TreeScope_Element,
                None,
                &listener,
                &[key],
            )
            .map_err(com)?;
        write(&root.join("available.done"), "")?;
        target(root, "disabled", class, Some(&host))?;
        let root_enabled = reader.desktop.CurrentIsEnabled().map_err(com)?.as_bool();
        let item_enabled = witness.CurrentIsEnabled().map_err(com)?.as_bool();
        let selected = selection.Select().err().map_or(0, |e| e.code().0 as u32);
        let invoked = open.Invoke().err().map_or(0, |e| e.code().0 as u32);
        let changed = selection.CurrentIsSelected().map_err(com)?.as_bool();
        println!(
            r#"{{"access":"disabled_patterns","root_enabled":{root_enabled},"item_enabled":{item_enabled},"selected":{changed},"select_hr":"{selected:08x}","invoke_hr":"{invoked:08x}"}}"#
        );
        verify!(
            !root_enabled
                && !item_enabled
                && !changed
                && selected == UIA_E_ELEMENTNOTENABLED
                && invoked == UIA_E_ELEMENTNOTENABLED
        );
        verify!(!witness.CurrentIsOffscreen().map_err(com)?.as_bool());
        reader.selection(BTreeSet::from([NEW.into()]))?;
        event(&enabled, key.0, 0)?;
        let prior = count(&enabled, key.0);
        done(
            root,
            "disabled",
            "disabled root and witness; cached Select/Invoke refused; selection preserved",
        )?;
        target(root, "invoke", class, Some(&host))?;
        event(&enabled, key.0, prior)?;
        verify!(
            reader.desktop.CurrentIsEnabled().map_err(com)?.as_bool()
                && witness.CurrentIsEnabled().map_err(com)?.as_bool()
        );
        selection.Select().map_err(com)?;
        verify!(selection.CurrentIsSelected().map_err(com)?.as_bool());
        reader.selection(BTreeSet::from([name.clone()]))?;
        open.Invoke().map_err(com)?;
    }
    stage("invoke", "UIA_Invoke_returned");
    // Only the host can assert receipt, arguments and dispatch count.
    write(&root.join("invoke.done"), "")
}

fn dense(root: &Path) -> AppResult<()> {
    let class = "RustIconLayer.Preview";
    let owner = target(root, "dense-top", class, None)?;
    let reader = Reader::new(&owner)?;
    let items = reader.tree(&owner)?;
    let name = format!("{}.txt", crate::check::input::dense::STEM);
    let selected = items.get(&name).ok_or("missing full label")?;
    let old = items.get("改名项.txt").ok_or("missing rename candidate")?;
    unsafe {
        let mut pt = POINT { x: 68, y: 36 };
        ClientToScreen(owner.hwnd, &mut pt).ok().map_err(com)?;
        verify!(WindowFromPoint(pt) == owner.hwnd);
        let hit = reader.app.ElementFromPoint(pt).map_err(com)?;
        verify!(hit.CurrentProcessId().map_err(com)? as u32 == owner.pid);
        let actual = hit.CurrentName().map_err(com)?;
        let focused = hit.CurrentHasKeyboardFocus().map_err(com)?.as_bool();
        println!(
            r#"{{"access":"dense-point","client":[68,36],"screen":[{},{}],"expected":"{name}","actual":"{actual}","focused":{focused}}}"#,
            pt.x, pt.y
        );
        verify!(
            actual == name.as_str()
                && focused
                && reader
                    .app
                    .CompareElements(&hit, selected)
                    .map_err(com)?
                    .as_bool()
        );
    }
    done(
        root,
        "dense-top",
        "full focused name at covered physical point",
    )?;
    let current = reader.tree(&target(root, "dense-renamed", class, Some(&owner))?)?;
    let renamed = current
        .get("中文名称.txt")
        .or_else(|| current.get("中文名称"))
        .ok_or("missing Chinese name")?;
    unsafe {
        verify!(
            reader
                .app
                .CompareElements(old, renamed)
                .map_err(com)?
                .as_bool()
        );
        let actual = old.CurrentName().map_err(com)?;
        let focused = old.CurrentHasKeyboardFocus().map_err(com)?.as_bool();
        println!(r#"{{"access":"dense-rename","name":"{actual}","focused":{focused}}}"#);
        verify!(focused && pattern(old)?.CurrentIsSelected().map_err(com)?.as_bool());
    }
    done(
        root,
        "dense-renamed",
        "renamed item retains UIA identity, selection and keyboard focus",
    )
}

pub(super) fn read(root: &Path, labels: bool) -> AppResult<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .map_err(com)?;
    let result = if labels { dense(root) } else { exercise(root) };
    if let Err(reason) = &result {
        println!(r#"{{"access":"reader","status":"fail","reason":{reason:?}}}"#);
    }
    unsafe {
        CoUninitialize();
    }
    result
}
