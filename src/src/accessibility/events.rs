//! Emit only after publishing the new tree and dropping the model borrow.
//! UIA can synchronously query the provider or re-enter the window here.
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

pub(super) fn changed(shared: &Arc<Shared>, old: &Tree, new: &Tree) {
    let root = provider::simple(shared, ROOT);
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
            .filter(|&&id| {
                old.item(id).ok().map(|i| i.selected) != new.item(id).ok().map(|i| i.selected)
            })
            .take(21)
            .count()
            > 20;
    let mut selection_changed = old.view.icons.iter().filter(|i| i.selected).count() != selected;
    for &id in &new.order {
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
        let item = provider::simple(shared, id);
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
                &provider::simple(shared, id),
                UIA_HasKeyboardFocusPropertyId,
                true,
                false,
            );
        }
        if let Some(id) = new.focus {
            let element = provider::simple(shared, id);
            property(&element, UIA_HasKeyboardFocusPropertyId, false, true);
            automation(&element, UIA_AutomationFocusChangedEventId);
        }
    }
}
