//! Exercise COM fragments and the real owner ticket path on our own
//! non-input desktop. No file invocation or shared input is permitted.
use super::*;
use crate::{
    AppResult, Item, check, fixture, menu,
    screens::{Layout, Monitor},
    shelf::{Layout as Shape, Placement, Store, Workspace},
    window::Window,
};
use windows::{
    Win32::{
        System::Ole::{SafeArrayDestroy, SafeArrayGetUBound},
        UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus, VK_ESCAPE},
    },
    core::{BSTR, Interface},
};

type Fragment = IRawElementProviderFragment;

fn text(node: &Fragment, property: UIA_PROPERTY_ID) -> String {
    let simple = node.cast::<IRawElementProviderSimple>().unwrap();
    let value = unsafe { simple.GetPropertyValue(property) }.unwrap();
    BSTR::try_from(&value).unwrap().to_string()
}

fn pattern<T: Interface>(node: &Fragment, pattern: UIA_PATTERN_ID) -> T {
    let simple = node.cast::<IRawElementProviderSimple>().unwrap();
    unsafe { simple.GetPatternProvider(pattern) }
        .unwrap()
        .cast()
        .unwrap()
}

fn selection_count(node: &Fragment) -> i32 {
    let selection: ISelectionProvider = pattern(node, UIA_SelectionPatternId);
    unsafe {
        let values = selection.GetSelection().unwrap();
        let n = SafeArrayGetUBound(values, 1).unwrap() + 1;
        SafeArrayDestroy(values).unwrap();
        n
    }
}

fn assert_strip(strip: &Fragment, required: bool) {
    let tabs: ISelectionProvider = pattern(strip, UIA_SelectionPatternId);
    let node: IRawElementProviderSimple = strip.cast().unwrap();
    unsafe {
        let property = node
            .GetPropertyValue(UIA_SelectionIsSelectionRequiredPropertyId)
            .unwrap();
        assert_eq!(bool::try_from(&property).unwrap(), required);
        assert_eq!(tabs.IsSelectionRequired().unwrap().as_bool(), required);
        assert!(!tabs.CanSelectMultiple().unwrap().as_bool());
    }
    assert_eq!(selection_count(strip), i32::from(required));
}

fn next(node: &Fragment) -> Fragment {
    unsafe { node.Navigate(NavigateDirection_NextSibling) }.unwrap()
}

fn first(node: &Fragment) -> Fragment {
    unsafe { node.Navigate(NavigateDirection_FirstChild) }.unwrap()
}

#[test]
fn shelf_controls_preserve_icon_contract_and_revoke_hidden_nodes() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let dir = fixture::fresh_dir("uia-shelf")?;
        let path = dir.join("note.txt");
        std::fs::write(&path, b"sample").map_err(|e| e.to_string())?;
        let app = Window::new(
            vec![Item {
                name: "note.txt".into(),
                source: path.into(),
            }],
            false,
        )?;
        app.menu_mode.set(menu::Mode::Builtin);
        unsafe {
            let _ = ShowWindow(app.hwnd, SW_SHOWNORMAL);
            if !IsWindowVisible(app.hwnd).as_bool() {
                let _ = ShowWindow(app.hwnd, SW_SHOWNORMAL);
            }
        }
        let (panel, one, two) = {
            let mut s = app.state.borrow_mut();
            let bounds = Rect {
                left: -40,
                top: -20,
                right: 600,
                bottom: 380,
            };
            s.resize(Layout {
                bounds,
                monitors: vec![Monitor {
                    id: "preview".into(),
                    work: bounds,
                    dpi: 96,
                }],
            })?;
            let mut ws = Workspace::default();
            let panel = ws.create(
                Shape::Grid,
                "草稿",
                Placement {
                    screen: "preview".into(),
                    x: 40,
                    y: 64,
                    width: 380,
                    height: 220,
                },
            )?;
            let one = ws.panels[0].active;
            let two = ws.add_tab(panel, "参考")?;
            ws.move_items(s.desktop.layout_items(), &[0], Some(one), 0)?;
            ws.activate(one)?;
            s.install_test_shelf(&dir, ws, false)?;
            s.desktop.select_item(0);
            (panel, one, two)
        };
        let count = app.check_access_lifetime();
        assert_eq!(count(), Some(1));
        let root: Fragment = provider::root(&app.access.shared).cast().unwrap();
        let icon = first(&root);
        let strip = next(&icon);
        let a = first(&strip);
        let b = next(&a);
        let more = next(&strip);
        let fold = next(&more);
        let active: ISelectionItemProvider = pattern(&a, UIA_SelectionItemPatternId);
        let target: ISelectionItemProvider = pattern(&b, UIA_SelectionItemPatternId);
        let automate = |node: &Fragment| text(node, UIA_AutomationIdPropertyId);
        let name = |node: &Fragment| text(node, UIA_NamePropertyId);
        assert_eq!(name(&icon), "note.txt");
        assert_eq!(name(&a), "草稿");
        assert_eq!(name(&b), "参考");
        assert_eq!(automate(&b), format!("shelf-{panel}-tab-{two}"));
        assert_eq!(automate(&fold), format!("shelf-{panel}-fold"));
        assert_eq!(automate(&more), format!("shelf-{panel}-more"));
        assert_eq!(selection_count(&root), 1);
        assert_strip(&strip, true);
        unsafe {
            assert!(active.IsSelected().unwrap().as_bool());
            assert!(!target.IsSelected().unwrap().as_bool());
            let parent = target.SelectionContainer().unwrap().cast().unwrap();
            assert_eq!(automate(&parent), automate(&strip));
            let probe: IRawElementProviderFragmentRoot = root.cast().unwrap();
            for node in [&a, &b, &more, &fold] {
                let r = node.BoundingRectangle().unwrap();
                assert!(r.width > 0.0 && r.height > 0.0);
                let hit = probe
                    .ElementProviderFromPoint(r.left + r.width / 2.0, r.top + r.height / 2.0)
                    .unwrap();
                assert_eq!(automate(&hit), automate(node));
            }
            // A plain isolated request and a disabled window both refuse
            // action. Only the exact fixture action is admitted below.
            assert_eq!(target.Select().unwrap_err().code(), REFUSED);
            let _ = EnableWindow(app.hwnd, false);
            assert_eq!(target.Select().unwrap_err().code(), DISABLED);
            let _ = EnableWindow(app.hwnd, true);
            assert!(active.IsSelected().unwrap().as_bool());
            app.permit_panel_test(PanelAction::Activate(panel, two));
            target.Select().unwrap();
            assert!(target.IsSelected().unwrap().as_bool());
            assert!(!active.IsSelected().unwrap().as_bool());
            assert_eq!(selection_count(&root), 0);
            assert_eq!(selection_count(&strip), 1);
            assert_eq!(icon.BoundingRectangle().unwrap_err().code(), STALE);
            assert_eq!(name(&more), "更多，参考");
            assert_eq!(name(&fold), "折叠，参考");

            // A covered active page stays active until explicitly replaced.
            let open = app.state.borrow().desktop.board.workspace().clone();
            let mut overlap = open.clone();
            let mut place = overlap.panels[0].placement.clone();
            place.x += 120;
            place.y -= 32;
            overlap.create(Shape::Grid, "遮挡第二页", place)?;
            let show = |ws| {
                app.state.borrow_mut().desktop.set_workspace(ws);
                app.sync_access();
            };
            show(overlap.clone());
            assert_strip(&strip, false);
            assert_eq!(selection_count(&root), 0);
            assert!(!active.IsSelected().unwrap().as_bool());
            assert_eq!(target.Select().unwrap_err().code(), STALE);
            assert_eq!(target.IsSelected().unwrap_err().code(), STALE);
            assert_eq!(active.AddToSelection().unwrap_err().code(), REFUSED);
            show(open);
            assert_strip(&strip, true);
            assert_eq!(target.IsSelected().unwrap_err().code(), STALE);
            let target: ISelectionItemProvider = pattern(&next(&a), UIA_SelectionItemPatternId);
            assert!(target.IsSelected().unwrap().as_bool());
            assert_eq!(target.RemoveFromSelection().unwrap_err().code(), REFUSED);
            assert_eq!(active.AddToSelection().unwrap_err().code(), REFUSED);
            let more = next(&strip);
            let fold = next(&more);
            let button: IExpandCollapseProvider = pattern(&fold, UIA_ExpandCollapsePatternId);
            let menu: IInvokeProvider = pattern(&more, UIA_InvokePatternId);
            assert_eq!(
                button.ExpandCollapseState().unwrap(),
                ExpandCollapseState_Expanded
            );
            app.permit_panel_test(PanelAction::Collapse(panel, true));
            button.Collapse().unwrap();
            assert_eq!(
                button.ExpandCollapseState().unwrap(),
                ExpandCollapseState_Collapsed
            );
            assert_eq!(name(&fold), "展开，参考");
            assert_eq!(target.Select().unwrap_err().code(), STALE);
            app.permit_panel_test(PanelAction::Collapse(panel, false));
            button.Expand().unwrap();
            assert_eq!(
                button.ExpandCollapseState().unwrap(),
                ExpandCollapseState_Expanded
            );
            assert_eq!(target.IsSelected().unwrap_err().code(), STALE);
            let reopened = first(&root);
            let new_a = first(&reopened);
            assert_eq!(automate(&new_a), format!("shelf-{panel}-tab-{one}"));
            app.permit_panel_test(PanelAction::Activate(panel, one));
            pattern::<ISelectionItemProvider>(&new_a, UIA_SelectionItemPatternId)
                .Select()
                .unwrap();
            assert_eq!(count(), Some(1));
            assert_eq!(icon.BoundingRectangle().unwrap_err().code(), STALE);
            assert_eq!(name(&first(&root)), "note.txt");

            // Invoke must have returned with the menu ticket still pending.
            // Only dismiss this owned popup, as in the private shelf tests.
            let _ = SetFocus(None);
            assert_ne!(GetFocus(), app.hwnd);
            app.permit_panel_test(PanelAction::More(panel));
            menu.Invoke().unwrap();
            let mut msg = MSG::default();
            assert!(PeekMessageW(&mut msg, Some(app.hwnd), ACTION, ACTION, PM_REMOVE).as_bool());
            PostMessageW(
                Some(app.hwnd),
                WM_KEYDOWN,
                WPARAM(VK_ESCAPE.0 as usize),
                LPARAM(1),
            )
            .unwrap();
            assert_eq!(DispatchMessageW(&msg).0, 1);
            assert_eq!(GetFocus(), app.hwnd);
            assert!(
                !PeekMessageW(
                    &mut msg,
                    Some(app.hwnd),
                    WM_KEYDOWN,
                    WM_KEYDOWN,
                    PM_NOREMOVE
                )
                .as_bool()
            );
            assert!(app.last_error.borrow().is_none());

            show(overlap);
            assert_strip(&reopened, false);
            app.permit_panel_test(PanelAction::Activate(panel, one));
            let first_tab: ISelectionItemProvider = pattern(&new_a, UIA_SelectionItemPatternId);
            first_tab.AddToSelection().unwrap();
            assert!(first_tab.IsSelected().unwrap().as_bool());
            assert_strip(&reopened, true);
        }
        assert_eq!(
            Store::isolated(&dir)?.record(),
            Some(app.state.borrow().desktop.board.workspace())
        );
        Ok(())
    })
}
