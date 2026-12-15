//! Emit only after publishing the new tree and dropping the model borrow.
//! UIA can synchronously query the provider or re-enter the window here.
use super::panels::Role;
use super::*;
use windows::Win32::System::Variant::{InitVariantFromDoubleArray, VARIANT};

fn property(
    element: &IRawElementProviderSimple,
    key: UIA_PROPERTY_ID,
    old: impl Into<VARIANT>,
    new: impl Into<VARIANT>,
) {
    unsafe {
        let _ = UiaRaiseAutomationPropertyChangedEvent(element, key, &old.into(), &new.into());
    }
}

fn bounds(r: Rect) -> Result<VARIANT> {
    unsafe {
        InitVariantFromDoubleArray(&[
            r.left.into(),
            r.top.into(),
            (r.right - r.left).into(),
            (r.bottom - r.top).into(),
        ])
    }
}

fn automation(element: &IRawElementProviderSimple, event: UIA_EVENT_ID) {
    unsafe {
        let _ = UiaRaiseAutomationEvent(element, event);
    }
}

fn control_changes(shared: &Arc<Shared>, old: &Tree, new: &Tree) {
    for (id, after) in new.controls.iter() {
        let Some(before) = old.controls.get(id) else {
            continue;
        };
        let enabled = (old.enabled(id), new.enabled(id));
        if before == after && enabled.0 == enabled.1 && old.view.visible == new.view.visible {
            continue;
        }
        let element = provider::simple(shared, new, id);
        if before.name != after.name {
            property(
                &element,
                UIA_NamePropertyId,
                before.name.as_str(),
                after.name.as_str(),
            );
        }
        if before.rect != after.rect
            && let (Ok(b), Ok(a)) = (bounds(before.rect), bounds(after.rect))
        {
            property(&element, UIA_BoundingRectanglePropertyId, b, a);
        }
        if enabled.0 != enabled.1 {
            property(&element, UIA_IsEnabledPropertyId, enabled.0, enabled.1);
        }
        if old.view.visible != new.view.visible {
            property(
                &element,
                UIA_IsOffscreenPropertyId,
                !old.view.visible,
                !new.view.visible,
            );
        }
        match (&before.role, &after.role) {
            (Role::Strip(b), Role::Strip(a)) => {
                if b.selected.is_some() != a.selected.is_some() {
                    property(
                        &element,
                        UIA_SelectionIsSelectionRequiredPropertyId,
                        b.selected.is_some(),
                        a.selected.is_some(),
                    );
                }
                if b.children != a.children {
                    unsafe {
                        let _ = UiaRaiseStructureChangedEvent(
                            &element,
                            StructureChangeType_ChildrenInvalidated,
                            std::ptr::null_mut(),
                            0,
                        );
                    }
                    automation(&element, UIA_Selection_InvalidatedEventId);
                }
            }
            (Role::Tab { selected: b, .. }, Role::Tab { selected: a, .. }) if b != a => {
                property(&element, UIA_SelectionItemIsSelectedPropertyId, *b, *a);
                automation(
                    &element,
                    if *a {
                        UIA_SelectionItem_ElementSelectedEventId
                    } else {
                        UIA_SelectionItem_ElementRemovedFromSelectionEventId
                    },
                );
            }
            (Role::Fold { collapsed: b }, Role::Fold { collapsed: a }) if b != a => {
                property(
                    &element,
                    UIA_ExpandCollapseExpandCollapseStatePropertyId,
                    provider::fold_state(*b).0,
                    provider::fold_state(*a).0,
                );
            }
            _ => {}
        }
    }
}

pub(super) fn changed(shared: &Arc<Shared>, old: &Tree, new: &Tree) {
    let root = provider::root(shared);
    if old.view.enabled != new.view.enabled {
        property(
            &root,
            UIA_IsEnabledPropertyId,
            old.view.enabled,
            new.view.enabled,
        );
    }
    let mut structure = None;
    if old.order.len() != new.order.len() || old.order.iter().any(|id| !new.slots.contains_key(id))
    {
        structure = Some(StructureChangeType_ChildrenInvalidated);
    } else if old.order != new.order {
        structure = Some(StructureChangeType_ChildrenReordered);
    }
    let selected = new.view.icons.iter().filter(|i| i.selected).count();
    let bulk = old.view.icons.len().max(new.view.icons.len()) > 32
        && new
            .order
            .iter()
            .take(new.view.icons.len())
            .filter(|&&id| {
                old.item(id).ok().map(|i| i.selected) != new.item(id).ok().map(|i| i.selected)
            })
            .take(21)
            .count()
            > 20;
    let mut selection_changed = old.view.icons.iter().filter(|i| i.selected).count() != selected;
    for &id in &new.order[..new.view.icons.len()] {
        let Ok(after) = new.item(id) else {
            continue;
        };
        let Ok(before) = old.item(id) else {
            selection_changed |= after.selected;
            continue;
        };
        if before == after && new.view.enabled == old.view.enabled {
            continue;
        }
        let item = provider::simple(shared, new, id);
        if before.name != after.name {
            property(
                &item,
                UIA_NamePropertyId,
                before.name.as_str(),
                after.name.as_str(),
            );
        }
        if old.enabled(id) != new.enabled(id) {
            property(
                &item,
                UIA_IsEnabledPropertyId,
                old.enabled(id),
                new.enabled(id),
            );
        }
        if before.rect != after.rect
            && let (Ok(b), Ok(a)) = (bounds(before.rect), bounds(after.rect))
        {
            property(&item, UIA_BoundingRectanglePropertyId, b, a);
        }
        if before.selected != after.selected {
            selection_changed = true;
            if !bulk {
                property(
                    &item,
                    UIA_SelectionItemIsSelectedPropertyId,
                    before.selected,
                    after.selected,
                );
                let event = if !after.selected {
                    UIA_SelectionItem_ElementRemovedFromSelectionEventId
                } else if selected == 1 {
                    UIA_SelectionItem_ElementSelectedEventId
                } else {
                    UIA_SelectionItem_ElementAddedToSelectionEventId
                };
                automation(&item, event);
            }
        }
    }
    control_changes(shared, old, new);
    if let Some(ty) = structure {
        unsafe {
            let _ = UiaRaiseStructureChangedEvent(&root, ty, std::ptr::null_mut(), 0);
        }
    }
    if selection_changed && (bulk || structure.is_some()) {
        automation(&root, UIA_Selection_InvalidatedEventId);
    }
    if old.focus != new.focus {
        if let Some(id) = old.focus
            && (id == ROOT || new.slots.contains_key(&id))
        {
            property(
                &provider::simple(shared, new, id),
                UIA_HasKeyboardFocusPropertyId,
                true,
                false,
            );
        }
        if let Some(id) = new.focus {
            let element = provider::simple(shared, new, id);
            property(&element, UIA_HasKeyboardFocusPropertyId, false, true);
            automation(&element, UIA_AutomationFocusChangedEventId);
        }
    }
}
