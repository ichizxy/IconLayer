//! A root List with icon fragments and independent shelf controls. Only shared
//! snapshots and the ticket channel ever cross apartments.
#![allow(non_upper_case_globals)]
use super::panels::Role;
use super::*;
use std::ptr::null_mut;
use windows::{
    Win32::System::{
        Com::SAFEARRAY,
        Ole::*,
        Variant::{VARENUM, VARIANT, VT_I4, VT_UNKNOWN},
    },
    core::{BOOL, IUnknown, IUnknownImpl, Interface, implement},
};

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    ISelectionProvider
)]
struct List {
    shared: Arc<Shared>,
    id: Id,
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    ISelectionItemProvider,
    IInvokeProvider
)]
struct Entry {
    shared: Arc<Shared>,
    id: Id,
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    ISelectionProvider
)]
struct Strip {
    shared: Arc<Shared>,
    id: Id,
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    ISelectionItemProvider
)]
struct Tab {
    shared: Arc<Shared>,
    id: Id,
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IExpandCollapseProvider
)]
struct Fold {
    shared: Arc<Shared>,
    id: Id,
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider
)]
struct More {
    shared: Arc<Shared>,
    id: Id,
}

pub(super) fn root(shared: &Arc<Shared>) -> IRawElementProviderSimple {
    List {
        shared: Arc::clone(shared),
        id: ROOT,
    }
    .into()
}

pub(super) fn simple(shared: &Arc<Shared>, tree: &Tree, id: Id) -> IRawElementProviderSimple {
    if id == ROOT {
        return root(shared);
    }
    let shared = Arc::clone(shared);
    match tree.controls.get(id).map(|c| &c.role) {
        Some(Role::Strip(_)) => Strip { shared, id }.into(),
        Some(Role::Tab { .. }) => Tab { shared, id }.into(),
        Some(Role::Fold { .. }) => Fold { shared, id }.into(),
        Some(Role::More) => More { shared, id }.into(),
        None => Entry { shared, id }.into(),
    }
}

fn fragment(shared: &Arc<Shared>, tree: &Tree, id: Id) -> Result<IRawElementProviderFragment> {
    simple(shared, tree, id).cast()
}

#[cfg(test)]
impl Surface {
    /// Resolve an owned window's client point through the actual COM root.
    pub(crate) fn provider_name(&self, at: crate::model::Point) -> String {
        let _lifetime = self.check_access_lifetime();
        let root: IRawElementProviderFragmentRoot = root(&self.access.shared).cast().unwrap();
        let mut pt = POINT { x: at.x, y: at.y };
        unsafe {
            ClientToScreen(self.hwnd, &mut pt).ok().unwrap();
            let hit = root
                .ElementProviderFromPoint(pt.x.into(), pt.y.into())
                .unwrap();
            let item: IRawElementProviderSimple = hit.cast().unwrap();
            let name = item.GetPropertyValue(UIA_NamePropertyId).unwrap();
            windows::core::BSTR::try_from(&name).unwrap().to_string()
        }
    }
}

fn array(
    kind: VARENUM,
    len: usize,
    write: impl FnOnce(*mut SAFEARRAY) -> Result<()>,
) -> Result<*mut SAFEARRAY> {
    let data = unsafe { SafeArrayCreateVector(kind, 0, len as u32) };
    if data.is_null() {
        return Err(E_OUTOFMEMORY.into());
    }
    if let Err(e) = write(data) {
        unsafe {
            let _ = SafeArrayDestroy(data);
        }
        return Err(e);
    }
    Ok(data)
}

pub(super) fn fold_state(collapsed: bool) -> ExpandCollapseState {
    if collapsed {
        ExpandCollapseState_Collapsed
    } else {
        ExpandCollapseState_Expanded
    }
}

fn property(tree: &Tree, id: Id, key: UIA_PROPERTY_ID) -> Result<VARIANT> {
    let root = id == ROOT;
    if let Some(control) = tree.controls.get(id) {
        return Ok(match (key, &control.role) {
            (UIA_ControlTypePropertyId, role) => match role {
                Role::Strip(_) => UIA_TabControlTypeId,
                Role::Tab { .. } => UIA_TabItemControlTypeId,
                Role::Fold { .. } | Role::More => UIA_ButtonControlTypeId,
            }
            .0
            .into(),
            (UIA_NamePropertyId, _) => control.name.as_str().into(),
            (UIA_AutomationIdPropertyId, _) => control.key.automation_id().as_str().into(),
            (UIA_HasKeyboardFocusPropertyId | UIA_IsKeyboardFocusablePropertyId, _) => false.into(),
            (UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId, _) => true.into(),
            (UIA_IsEnabledPropertyId, _) => tree.enabled(id).into(),
            (UIA_IsOffscreenPropertyId, _) => (!tree.view.visible).into(),
            (UIA_SelectionItemIsSelectedPropertyId, Role::Tab { selected, .. }) => {
                (*selected).into()
            }
            (UIA_SelectionCanSelectMultiplePropertyId, Role::Strip(_)) => false.into(),
            (UIA_SelectionIsSelectionRequiredPropertyId, Role::Strip(tabs)) => {
                tabs.selected.is_some().into()
            }
            (UIA_ExpandCollapseExpandCollapseStatePropertyId, Role::Fold { collapsed }) => {
                fold_state(*collapsed).0.into()
            }
            _ => VARIANT::default(),
        });
    }
    Ok(match key {
        UIA_ControlTypePropertyId => if root {
            UIA_ListControlTypeId.0
        } else {
            UIA_ListItemControlTypeId.0
        }
        .into(),
        UIA_NamePropertyId => if root {
            "桌面"
        } else {
            tree.item(id)?.name.as_str()
        }
        .into(),
        UIA_AutomationIdPropertyId => {
            if root {
                "desktop".into()
            } else {
                format!("item-{id}").as_str().into()
            }
        }
        UIA_HasKeyboardFocusPropertyId => (tree.focus == Some(id)).into(),
        UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => true.into(),
        UIA_IsKeyboardFocusablePropertyId | UIA_IsEnabledPropertyId => tree.enabled(id).into(),
        UIA_IsOffscreenPropertyId => (!tree.view.visible).into(),
        UIA_SelectionItemIsSelectedPropertyId if !root => tree.item(id)?.selected.into(),
        UIA_SelectionCanSelectMultiplePropertyId if root => true.into(),
        UIA_SelectionIsSelectionRequiredPropertyId if root => false.into(),
        _ => VARIANT::default(),
    })
}

fn navigate(tree: &Tree, id: Id, direction: NavigateDirection) -> Result<Id> {
    if let Some(node) = tree.controls.get(id) {
        match &node.role {
            Role::Tab { parent, .. } => {
                if direction == NavigateDirection_Parent {
                    return Ok(*parent);
                }
                let siblings = &tree.controls.tabs(*parent)?.children;
                let i = siblings
                    .iter()
                    .position(|&child| child == id)
                    .ok_or(STALE)?;
                return sibling(siblings, i, direction);
            }
            Role::Strip(tabs) if direction == NavigateDirection_FirstChild => {
                return tabs.children.first().copied().ok_or_else(|| S_FALSE.into());
            }
            Role::Strip(tabs) if direction == NavigateDirection_LastChild => {
                return tabs.children.last().copied().ok_or_else(|| S_FALSE.into());
            }
            _ => {}
        }
    }
    let target = if id == ROOT {
        match direction {
            NavigateDirection_FirstChild => tree.order.first(),
            NavigateDirection_LastChild => tree.order.last(),
            _ => None,
        }
    } else {
        let &i = tree.slots.get(&id).ok_or(STALE)?;
        if direction == NavigateDirection_Parent {
            return Ok(ROOT);
        }
        return sibling(&tree.order, i, direction);
    };
    target.copied().ok_or_else(|| S_FALSE.into())
}

fn sibling(order: &[Id], i: usize, direction: NavigateDirection) -> Result<Id> {
    match direction {
        NavigateDirection_NextSibling => order.get(i + 1),
        NavigateDirection_PreviousSibling => i.checked_sub(1).and_then(|j| order.get(j)),
        _ => None,
    }
    .copied()
    .ok_or_else(|| S_FALSE.into())
}

macro_rules! element {
    ($provider:ty) => {
        impl IRawElementProviderSimple_Impl for $provider {
            fn ProviderOptions(&self) -> Result<ProviderOptions> {
                Ok(ProviderOptions_ServerSideProvider | ProviderOptions_ProviderOwnsSetFocus)
            }
            fn GetPatternProvider(&self, key: UIA_PATTERN_ID) -> Result<IUnknown> {
                let t = self.shared.tree(self.id)?;
                let supported = match t.controls.get(self.id).map(|c| &c.role) {
                    Some(Role::Strip(_)) => key == UIA_SelectionPatternId,
                    Some(Role::Tab { .. }) => key == UIA_SelectionItemPatternId,
                    Some(Role::Fold { .. }) => key == UIA_ExpandCollapsePatternId,
                    Some(Role::More) => key == UIA_InvokePatternId,
                    None if self.id == ROOT => key == UIA_SelectionPatternId,
                    None => {
                        key == UIA_SelectionItemPatternId
                            || key == UIA_InvokePatternId && t.item(self.id)?.invokable
                    }
                };
                if supported {
                    Ok(self.to_interface())
                } else {
                    Err(S_FALSE.into())
                }
            }
            fn GetPropertyValue(&self, key: UIA_PROPERTY_ID) -> Result<VARIANT> {
                let t = self.shared.tree(self.id)?;
                property(&t, self.id, key)
            }
            fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
                if self.id != ROOT {
                    return Err(S_FALSE.into());
                }
                self.shared.tree(ROOT)?;
                unsafe { UiaHostProviderFromHwnd(self.shared.hwnd()) }
            }
        }
        impl IRawElementProviderFragment_Impl for $provider {
            fn Navigate(
                &self,
                direction: NavigateDirection,
            ) -> Result<IRawElementProviderFragment> {
                let tree = self.shared.tree(self.id)?;
                fragment(&self.shared, &tree, navigate(&tree, self.id, direction)?)
            }
            fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
                self.shared.tree(self.id)?;
                if self.id == ROOT {
                    return Ok(null_mut());
                }
                array(VT_I4, 2, |a| {
                    for (i, n) in [UiaAppendRuntimeId as i32, self.id].iter().enumerate() {
                        unsafe {
                            SafeArrayPutElement(a, &(i as i32), std::ptr::from_ref(n).cast())?;
                        }
                    }
                    Ok(())
                })
            }
            fn BoundingRectangle(&self) -> Result<UiaRect> {
                let t = self.shared.tree(self.id)?;
                let r = if self.id == ROOT {
                    t.bounds
                } else if let Some(control) = t.controls.get(self.id) {
                    control.rect
                } else {
                    t.item(self.id)?.rect
                };
                Ok(UiaRect {
                    left: r.left.into(),
                    top: r.top.into(),
                    width: (r.right - r.left).into(),
                    height: (r.bottom - r.top).into(),
                })
            }
            fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
                Ok(null_mut())
            }
            fn SetFocus(&self) -> Result<()> {
                self.shared.request(self.id, Action::Focus)
            }
            fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
                self.shared.tree(self.id)?;
                root(&self.shared).cast()
            }
        }
    };
}
element!(List_Impl);
element!(Entry_Impl);
element!(Tab_Impl);
element!(Strip_Impl);
element!(Fold_Impl);
element!(More_Impl);

impl IRawElementProviderFragmentRoot_Impl for List_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let tree = self.shared.tree(ROOT)?;
        let point = crate::model::Point {
            x: x.floor() as i32,
            y: y.floor() as i32,
        };
        if !tree.bounds.contains(point) {
            return Err(S_FALSE.into());
        }
        fragment(&self.shared, &tree, tree.at(point))
    }
    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let tree = self.shared.tree(ROOT)?;
        fragment(&self.shared, &tree, tree.focus.ok_or(S_FALSE)?)
    }
}

fn selection(shared: &Arc<Shared>, tree: &Tree, selected: &[Id]) -> Result<*mut SAFEARRAY> {
    array(VT_UNKNOWN, selected.len(), |a| {
        for (i, &id) in selected.iter().enumerate() {
            // VT_UNKNOWN takes the interface pointer, not its address.
            let child = simple(shared, tree, id);
            unsafe {
                SafeArrayPutElement(a, &(i as i32), child.as_raw())?;
            }
        }
        Ok(())
    })
}

impl ISelectionProvider_Impl for List_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let tree = self.shared.tree(ROOT)?;
        let selected = tree
            .order
            .iter()
            .take(tree.view.icons.len())
            .copied()
            .filter(|id| tree.item(*id).is_ok_and(|i| i.selected))
            .collect::<Vec<_>>();
        selection(&self.shared, &tree, &selected)
    }
    fn CanSelectMultiple(&self) -> Result<BOOL> {
        Ok(true.into())
    }
    fn IsSelectionRequired(&self) -> Result<BOOL> {
        Ok(false.into())
    }
}

impl ISelectionItemProvider_Impl for Entry_Impl {
    fn Select(&self) -> Result<()> {
        self.shared.request(self.id, Action::Select)
    }
    fn AddToSelection(&self) -> Result<()> {
        self.shared.request(self.id, Action::Add)
    }
    fn RemoveFromSelection(&self) -> Result<()> {
        self.shared.request(self.id, Action::Remove)
    }
    fn IsSelected(&self) -> Result<BOOL> {
        Ok(self.shared.tree(self.id)?.item(self.id)?.selected.into())
    }
    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        self.shared.tree(self.id)?;
        Ok(root(&self.shared))
    }
}

impl IInvokeProvider_Impl for Entry_Impl {
    fn Invoke(&self) -> Result<()> {
        self.shared.request(self.id, Action::Invoke)
    }
}

impl ISelectionProvider_Impl for Strip_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let tree = self.shared.tree(self.id)?;
        let selected = tree.controls.tabs(self.id)?.selected;
        selection(&self.shared, &tree, selected.as_slice())
    }
    fn CanSelectMultiple(&self) -> Result<BOOL> {
        self.shared.tree(self.id)?;
        Ok(false.into())
    }
    fn IsSelectionRequired(&self) -> Result<BOOL> {
        let tree = self.shared.tree(self.id)?;
        Ok(tree.controls.tabs(self.id)?.selected.is_some().into())
    }
}

impl Tab_Impl {
    fn activate(&self, tree: &Tree) -> Result<()> {
        self.shared.panel_at(tree, self.id, |key| match key {
            Key::Tab(p, t) => Some(PanelAction::Activate(p, t)),
            _ => None,
        })
    }
}

impl ISelectionItemProvider_Impl for Tab_Impl {
    fn Select(&self) -> Result<()> {
        let tree = self.shared.tree(self.id)?;
        self.activate(&tree)
    }
    fn AddToSelection(&self) -> Result<()> {
        let tree = self.shared.tree(self.id)?;
        let Role::Tab { parent, .. } = tree.controls.get(self.id).ok_or(STALE)?.role else {
            return Err(STALE.into());
        };
        match tree.controls.tabs(parent)?.selected {
            Some(id) if id == self.id => Ok(()),
            Some(_) => Err(REFUSED.into()),
            None => self.activate(&tree),
        }
    }
    fn RemoveFromSelection(&self) -> Result<()> {
        self.shared.tree(self.id)?;
        Err(REFUSED.into())
    }
    fn IsSelected(&self) -> Result<BOOL> {
        let tree = self.shared.tree(self.id)?;
        let Role::Tab { selected, .. } = tree.controls.get(self.id).ok_or(STALE)?.role else {
            return Err(STALE.into());
        };
        Ok(selected.into())
    }
    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        let tree = self.shared.tree(self.id)?;
        let Role::Tab { parent, .. } = tree.controls.get(self.id).ok_or(STALE)?.role else {
            return Err(STALE.into());
        };
        Ok(simple(&self.shared, &tree, parent))
    }
}

impl IExpandCollapseProvider_Impl for Fold_Impl {
    fn Expand(&self) -> Result<()> {
        self.shared.panel(self.id, |key| match key {
            Key::Fold(p) => Some(PanelAction::Collapse(p, false)),
            _ => None,
        })
    }
    fn Collapse(&self) -> Result<()> {
        self.shared.panel(self.id, |key| match key {
            Key::Fold(p) => Some(PanelAction::Collapse(p, true)),
            _ => None,
        })
    }
    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        let tree = self.shared.tree(self.id)?;
        let Role::Fold { collapsed } = tree.controls.get(self.id).ok_or(STALE)?.role else {
            return Err(STALE.into());
        };
        Ok(fold_state(collapsed))
    }
}

impl IInvokeProvider_Impl for More_Impl {
    fn Invoke(&self) -> Result<()> {
        self.shared.panel(self.id, |key| match key {
            Key::More(p) => Some(PanelAction::More(p)),
            _ => None,
        })
    }
}
