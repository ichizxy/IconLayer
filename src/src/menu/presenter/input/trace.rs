//! Bounded private-popup history. Never include labels, keyboard text, paths,
//! cursor coordinates or native handles. Tokens only identify rows in this menu.
use super::*;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicUsize, Ordering},
};

pub(super) struct Trace {
    generation: usize,
    order: usize,
    header: String,
    events: VecDeque<String>,
}

impl Session<'_> {
    pub(in crate::menu::presenter) fn trace_route(&mut self, positions: &[usize]) {
        assert!(crate::session::isolated());
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let instance = NEXT.fetch_add(1, Ordering::Relaxed);
        let header = format!(
            "popup={instance} dpi={} organized={} route={positions:?} initial_ctrl={} initial_alt={}",
            self.skin.scale.dpi,
            crate::settings::menu_organization_enabled(),
            key_down(VK_CONTROL),
            key_down(VK_MENU)
        );
        self.trace = Some(Trace {
            generation: 1,
            order: 0,
            header,
            events: VecDeque::new(),
        });
    }

    pub(in crate::menu::presenter) fn trace_target(&mut self, depth: usize, index: usize) {
        let Some(trace) = &mut self.trace else { return };
        let rows = &self.stack[depth].panel.rows;
        let target = match rows.get(index) {
            None => "missing".to_owned(),
            Some(row) => {
                let kind = if row.folder {
                    "folder"
                } else if row.submenu() {
                    "branch"
                } else if row.separator() {
                    "separator"
                } else if row.command.is_some() {
                    "command"
                } else {
                    "heading"
                };
                format!(
                    "{kind} enabled={} token={:?} lazy={:?}",
                    row.enabled(),
                    row.command,
                    row.lazy
                )
            }
        };
        trace.header.push_str(&format!(
            "\n  gen={} depth={depth} rows={} display={index} {target}",
            trace.generation,
            rows.len()
        ));
    }

    pub(in crate::menu::presenter) fn trace_finish(&self, failed: bool) {
        if let Some(t) = &self.trace
            && (failed
                || std::env::var_os("ICON_LAYER_MENU_TRACE").as_deref() == Some("1".as_ref()))
        {
            eprintln!("{}", t.header);
            for line in &t.events {
                eprintln!("  {line}");
            }
        }
    }

    fn state(&self) -> String {
        let selected: Vec<_> = self.stack.iter().map(|p| p.panel.layout.selected).collect();
        format!(
            "selected={selected:?} hover={:?}",
            self.hover.map(|(_, h)| h)
        )
    }

    pub(super) fn trace_before(&self, msg: Option<&MSG>) -> Option<(usize, String)> {
        self.trace.as_ref()?;
        let source = if let Some(m) = msg {
            let level = self.stack.iter().position(|p| p.hwnd == m.hwnd);
            match m.message {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    let name = match VIRTUAL_KEY(m.wParam.0 as u16) {
                        VK_HOME => "home",
                        VK_END => "end",
                        VK_DOWN => "down",
                        VK_UP => "up",
                        VK_LEFT => "left",
                        VK_RIGHT => "right",
                        VK_ESCAPE => "esc",
                        VK_RETURN => "enter",
                        _ => "other",
                    };
                    format!(
                        "key={name} to={level:?} ctrl={} alt={}",
                        key_down(VK_CONTROL),
                        key_down(VK_MENU)
                    )
                }
                WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL
                    if let Some(i) = level =>
                {
                    let p = self.mouse_point(i, m);
                    let hit = self.stack[i].panel.layout.hit(p);
                    format!(
                        "mouse={:x} to={i} hit={hit:?} stationary={}",
                        m.message,
                        self.keyboard_at == Some(p)
                    )
                }
                WM_MOUSELEAVE | WM_MOUSEMOVE | access::ACTION => {
                    format!("msg={:x} to={level:?}", m.message)
                }
                _ => return None,
            }
        } else if self.hover.is_some_and(|(time, _)| Instant::now() >= time) {
            "timer".to_owned()
        } else {
            return None;
        };
        Some((self.stack.len(), format!("{source} {}", self.state())))
    }

    pub(super) fn trace_after(&mut self, before: Option<(usize, String)>) {
        let Some((depth, before)) = before else {
            return;
        };
        let after = self.state();
        let t = self.trace.as_mut().unwrap();
        t.generation += usize::from(self.stack.len() > depth);
        t.order += 1;
        if t.events.len() == 48 {
            t.events.pop_front();
        }
        t.events.push_back(format!(
            "#{} gen={} {before} -> {after}",
            t.order, t.generation
        ));
    }
}
