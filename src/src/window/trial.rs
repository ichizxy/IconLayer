//! Positive input allowlist for supervised read-only views. Unknown client input
//! must not reach DefWindowProc on a child (in particular the native parent).
use super::*;
use crate::live::trial::dnd::Pair;

// No timers (would rescan the directory), UIA actions, file commands,
// clipboard, or mouse/keyboard dispatch on the private copy pair. The
// fixture explicitly drives just the OLE endpoint on this STA.
pub(super) fn fixture_message(msg: u32) -> bool {
    matches!(
        msg,
        WM_CLOSE
            | WM_DESTROY
            | WM_NCDESTROY
            | WM_SHOWWINDOW
            | WM_PAINT
            | WM_ERASEBKGND
            | WM_WINDOWPOSCHANGING
            | WM_WINDOWPOSCHANGED
            | WM_NCCALCSIZE
            | WM_NCHITTEST
            | WM_NCPAINT
            | WM_NCACTIVATE
            | WM_ENABLE
            | WM_SIZE
            | WM_DPICHANGED
            | WM_GETTEXT
            | WM_GETTEXTLENGTH
    )
}

impl Window {
    pub(crate) fn copy_pair(pair: &Pair, layer: bool) -> AppResult<Self> {
        pair.verify()?;
        let items = pair.items(layer);
        let source = Source::new(&items, false)?;
        let app = Self::build(items, source, None, false, layer, None, true)?;
        if layer {
            let (id, px) = {
                let s = app.state.borrow();
                let id = s
                    .stamps
                    .iter()
                    .position(|v| v.is_some_and(|v| v.is_directory()))
                    .ok_or("缺少收件夹")?;
                let icon = s.desktop.icon_frame(id).icon;
                (id, icon.right - icon.left)
            };
            let images = Images::copy_sample_folder(id, px)?;
            app.state.borrow_mut().images = images;
            app.paint(None)?;
        }
        Ok(app)
    }

    // Reflow only the independently verified manifest. No directory
    // discovery, thumbnail requests or clipboard state in this mode.
    pub(crate) fn refresh_pair(&self, pair: &Pair) -> AppResult<()> {
        if self.controls != Controls::CopyFixture || self.closed.get() {
            return Err("投放检查窗口已失效".into());
        }
        pair.verify()?;
        let (mut source, layer) = {
            let s = self.state.borrow();
            (s.source.clone(), s.layered)
        };
        let list = Listing::collect(source.initial(pair.items(layer))?);
        if list.items.iter().any(|i| {
            std::path::Path::new(&i.source).parent() != Some(std::path::Path::new(&source.dir))
        }) {
            return Err("检查窗口与样本不符".into());
        }
        let mut state = self.state.borrow_mut();
        let mapping = snapshot::mapping(&state.items, &state.stamps, &list.items, &list.stamps);
        let mut next = Desktop::listed(list.rows(&source, false, false), state.desktop.view());
        state
            .layout
            .reflow(&list.items, state.checkboxes, &mut next)?;
        state.desktop.replace(next, &mapping)?;
        state.items = list.items;
        state.stamps = list.stamps;
        state.parsing = list.parsing;
        state.generation += 1;
        drop(state);
        self.paint(None)?;
        self.redraw();
        self.check_error()
    }
}

impl Surface {
    pub(super) fn trial_filter(
        &self,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> AppResult<Option<LRESULT>> {
        let layer = self.trial.as_ref().is_some_and(Permit::layered);
        let consume = Some(LRESULT(0));
        match msg {
            WM_TIMER if w.0 == 1 => {
                self.observe()?;
                // A drag across DPIs can request a new Shell icon size.
                // Refresh it without running the normal rescan/save timer.
                if self.controls == Controls::Review
                    && !self.closed.get()
                    && self.state.borrow_mut().images.poll()
                {
                    self.redraw();
                }
            }
            WM_ENABLE if w.0 == 0 => return Err("试验图层已停用".into()),
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SYSCOLORCHANGE => {
                return Err("试验环境发生变化".into());
            }
            WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize && l.0 & (1 << 30) == 0
                && crate::check::accept(self.hwnd, msg, w, l) && unsafe { GetFocus() } == self.hwnd => {
                    if self.state.borrow().press.is_some() {
                        self.cancel();
                        self.redraw();
                    } else {
                        self.message(WM_CLOSE, WPARAM(0), LPARAM(0))?;
                    }
            }
            WM_SYSKEYDOWN if w.0 == VK_F4.0 as usize && l.0 & (1 << 29) != 0
                && crate::check::accept(self.hwnd, msg, w, l) && unsafe { GetFocus() } == self.hwnd => {
                    self.message(WM_CLOSE, WPARAM(0), LPARAM(0))?;
            }
            WM_MOUSEACTIVATE if layer => {
                let left = matches!((l.0 as u32) >> 16, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK);
                return Ok(Some(LRESULT(
                    if left { MA_ACTIVATE } else { MA_NOACTIVATE } as _,
                )));
            }
            WM_SETCURSOR if layer => {
                unsafe {
                    SetCursor(Some(LoadCursorW(None, IDC_ARROW).map_err(error)?));
                }
                return Ok(Some(LRESULT(1)));
            }
            WM_GETDLGCODE if layer => return Ok(Some(LRESULT(4))), // DLGC_WANTALLKEYS
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_MOUSEMOVE | WM_MOUSELEAVE
                // No focus or capture before the handshake or during rollback.
                if !self.closed.get()
                    && (!layer || self.state.borrow().session.is_some())
                    && unsafe { IsWindowVisible(self.hwnd) }.as_bool()
                => {
                    return Ok(None);
            }
            // Read-only UIA. access_action also denies all actions if they
            // arrive through an already-held provider.
            WM_GETOBJECT
            | crate::accessibility::ACTION
            | WM_SETFOCUS
            | WM_KILLFOCUS
            | WM_CANCELMODE
            | WM_CAPTURECHANGED
            | WM_CLOSE
            | WM_DESTROY
            | WM_NCDESTROY
            | WM_SHOWWINDOW
            | WM_PAINT
            | WM_ERASEBKGND
            | WM_PRINTCLIENT
            | WM_WINDOWPOSCHANGING
            | WM_WINDOWPOSCHANGED
            | WM_NCCALCSIZE
            | WM_NCHITTEST
            | WM_NCPAINT
            | WM_NCACTIVATE
            | WM_ACTIVATE
            | WM_ACTIVATEAPP
            | WM_ENABLE
            | WM_GETTEXT
            | WM_GETTEXTLENGTH
            | WM_QUERYENDSESSION
            | WM_ENDSESSION => return Ok(None),
            WM_SIZE | WM_SETCURSOR | WM_MOUSEACTIVATE | WM_NCMOUSEMOVE | WM_NCLBUTTONDOWN
            | WM_NCLBUTTONUP | WM_NCLBUTTONDBLCLK | WM_NCMOUSELEAVE
                if !layer =>
            {
                return Ok(None);
            }
            WM_SYSCOMMAND
                if !layer
                    && matches!(
                        (w.0 as u32) & 0xfff0,
                        SC_CLOSE | SC_MOVE | SC_SIZE | SC_MAXIMIZE | SC_RESTORE | SC_MINIMIZE
                    ) =>
            {
                return Ok(None);
            }
            _ => {}
        }
        Ok(consume)
    }

    pub(crate) fn trial_observation(&self, phase: &str) {
        let (selected, focused) = {
            let state = self.state.borrow();
            (state.desktop.selection().count(), state.focused)
        };
        let capture = unsafe { GetCapture() } == self.hwnd;
        println!(
            r#"{{"trial":"{phase}","tick":{},"selected":{selected},"focused":{focused},"captured":{capture}}}"#,
            crate::live::trial::tick()
        );
    }
}
