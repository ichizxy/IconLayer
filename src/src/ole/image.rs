use crate::{
    AppResult,
    model::Point,
    pixels::{Dib, Image},
    shell,
};
use windows::Win32::{
    Foundation::*,
    System::{Com::*, Ole::DROPEFFECT},
    UI::Shell::*,
};

// InitializeFromBitmap premultiplies alpha itself. The renderer already
// premultiplied once; undo it here to keep soft icon edges from going black.
fn straight(pixel: u32) -> u32 {
    let a = pixel >> 24;
    if a == 0 {
        return 0;
    }
    let channel = |shift: u32| ((((pixel >> shift) & 255) * 255 + a / 2) / a).min(255);
    (a << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

pub(super) fn attach(data: &IDataObject, image: Image, grip: Point) -> AppResult<()> {
    let mut dib = Dib::new(image.w, image.h)?;
    for (dest, src) in dib.pixels().iter_mut().zip(image.data) {
        *dest = straight(src);
    }
    let drag = SHDRAGIMAGE {
        sizeDragImage: SIZE {
            cx: image.w,
            cy: image.h,
        },
        ptOffset: POINT {
            x: grip.x,
            y: grip.y,
        },
        hbmpDragImage: dib.unselect(),
        crColorKey: COLORREF(u32::MAX),
    };
    unsafe {
        let helper: IDragSourceHelper =
            CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)
                .map_err(shell::error)?;
        helper
            .InitializeFromBitmap(&drag, data)
            .map_err(shell::error)?;
        // Ownership transfers to the drag image manager on success.
        dib.bitmap = Default::default();
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Preview(Option<IDropTargetHelper>);

impl Preview {
    pub fn update(
        &mut self,
        hwnd: HWND,
        data: &IDataObject,
        pt: POINT,
        effect: DROPEFFECT,
        layout: bool,
    ) {
        unsafe {
            if layout {
                // The host paints the entire moving group, not a second,
                // detached copy of the leading icon under the pointer.
                self.clear();
            } else if let Some(helper) = &self.0 {
                let _ = helper.DragOver(&pt, effect);
            } else if let Ok(helper) = CoCreateInstance::<_, IDropTargetHelper>(
                &CLSID_DragDropHelper,
                None,
                CLSCTX_INPROC_SERVER,
            ) && helper.DragEnter(hwnd, data, &pt, effect).is_ok()
            {
                self.0 = Some(helper);
            }
        }
    }

    pub fn finish(&mut self, data: &IDataObject, pt: POINT, effect: DROPEFFECT) {
        if let Some(helper) = self.0.take() {
            let _ = unsafe { helper.Drop(data, &pt, effect) };
        }
    }

    fn clear(&mut self) {
        if let Some(helper) = self.0.take() {
            let _ = unsafe { helper.DragLeave() };
        }
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn straight_alpha_before_shell_multiplies() {
        for p in [0, 0x01000001, 0x80804020, 0xff112233] {
            assert_eq!(
                crate::pixels::fade(super::straight(p) | 0xff000000, p >> 24),
                p
            );
        }
    }
}
