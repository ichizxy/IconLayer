//! A root List and ListItem fragments. Providers are agile; only shared
//! snapshots and the ticket channel ever cross apartments.
#![allow(non_upper_case_globals)]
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

pub(super) fn simple(shared: &Arc<Shared>, id: Id) -> IRawElementProviderSimple {
    let shared = Arc::clone(shared);
    if id == ROOT {
        List { shared, id }.into()
    } else {
        Entry { shared, id }.into()
    }
}

fn fragment(shared: &Arc<Shared>, id: Id) -> Result<IRawElementProviderFragment> {
    simple(shared, id).cast()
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

fn property(tree: &Tree, id: Id, key: UIA_PROPERTY_ID) -> Result<VARIANT> {
    let root = id == ROOT;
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
    let target = if id == ROOT {
        match direction {
            NavigateDirection_FirstChild => tree.order.first(),
            NavigateDirection_LastChild => tree.order.last(),
            _ => None,
        }
    } else {
        let &i = tree.slots.get(&id).ok_or(STALE)?;
        match direction {
            NavigateDirection_Parent => return Ok(ROOT),
            NavigateDirection_NextSibling => tree.order.get(i + 1),
            NavigateDirection_PreviousSibling => i.checked_sub(1).and_then(|j| tree.order.get(j)),
            _ => None,
        }
    };
    target.copied().ok_or_else(|| S_FALSE.into())
}

macro_rules! element {
    ($provider:ty) => {
        impl IRawElementProviderSimple_Impl for $provider {
            fn ProviderOptions(&self) -> Result<ProviderOptions> {
                Ok(ProviderOptions_ServerSideProvider | ProviderOptions_ProviderOwnsSetFocus)
            }
            fn GetPatternProvider(&self, key: UIA_PATTERN_ID) -> Result<IUnknown> {
                let t = self.shared.tree(self.id)?;
                let supported = if self.id == ROOT {
                    key == UIA_SelectionPatternId
                } else {
                    key == UIA_SelectionItemPatternId
                        || key == UIA_InvokePatternId && t.item(self.id)?.invokable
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
                fragment(&self.shared, navigate(&tree, self.id, direction)?)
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
                simple(&self.shared, ROOT).cast()
            }
        }
    };
}
element!(List_Impl);
element!(Entry_Impl);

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
        // Use the exact extra strip rather than expanding the item's
        // bounding box across the clickable centres of the whole row.
        if let Some((index, rect)) = tree.view.caption
            && rect.contains(point)
            && let Some(i) = tree.view.icons.iter().position(|item| item.index == index)
        {
            return fragment(&self.shared, tree.order[i]);
        }
        // The expanded label of a lone selection is painted last.
        let expanded = tree
            .view
            .icons
            .iter()
            .filter(|i| i.selected)
            .take(2)
            .count()
            == 1;
        let hit = tree
            .slots
            .iter()
            .filter(|(_, i)| tree.view.icons[**i].rect.contains(point))
            .max_by_key(|(_, i)| {
                let icon = &tree.view.icons[**i];
                (expanded && icon.selected, icon.index)
            })
            .map_or(ROOT, |(id, _)| *id);
        fragment(&self.shared, hit)
    }
    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let tree = self.shared.tree(ROOT)?;
        fragment(&self.shared, tree.focus.ok_or(S_FALSE)?)
    }
}

impl ISelectionProvider_Impl for List_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let tree = self.shared.tree(ROOT)?;
        let selected = tree
            .order
            .iter()
            .copied()
            .filter(|id| tree.item(*id).is_ok_and(|i| i.selected))
            .collect::<Vec<_>>();
        array(VT_UNKNOWN, selected.len(), |a| {
            for (i, id) in selected.into_iter().enumerate() {
                // VT_UNKNOWN takes the interface pointer, not its address.
                let child = simple(&self.shared, id);
                unsafe {
                    SafeArrayPutElement(a, &(i as i32), child.as_raw())?;
                }
            }
            Ok(())
        })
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
        Ok(simple(&self.shared, ROOT))
    }
}

impl IInvokeProvider_Impl for Entry_Impl {
    fn Invoke(&self) -> Result<()> {
        self.shared.request(self.id, Action::Invoke)
    }
}
