//! Own the installed listing, its source and generation. Only validated
//! reads and verified copy manifests can commit, after a successful reflow.
//! Mouse transitions live in `mouse`; other consumers can only query them.
use super::*;
use crate::live::trial::dnd::Pair;
use desktop_core::refresh::{Kind, Ticket};

pub(super) mod mouse;

pub struct State {
    listing: Listing,
    source: Source,
    generation: u64,
    pub desktop: Desktop,
    folder_sizes: folders::Service,
    pub(super) browser: browser::Browser,
    pub canvas: Canvas,
    pub images: Images,
    pub(super) hwnd: HWND,
    pub(super) layout: Layout,
    // The pressure fixture uses the production compositor but never the
    // personal source, live session, clipboard, or incoming file operations.
    pub(super) layered: bool,
    pub(super) refresh_epoch: Instant,
    pub(super) refresh: refresh::Refresh,
    pub(super) checkboxes: bool,
    pub(super) settings_open: bool,
    // Presentation only. Saves, display handoffs, OLE and accessibility
    // continue to observe the committed desktop during the modal loop.
    pub(super) grid_preview: Option<Desktop>,
    pub(super) shelf: Option<AppResult<containers::Session>>,
    pub(super) profiles: Option<profiles::Profiles>,
    pub single_click: bool,
    pub(super) focused: bool,
    mouse: mouse::Mouse,
    pub session: Option<Weak<crate::live::Session>>,
    pub(super) inbound_fixture: Option<OsString>,
    pub(super) files: Rc<crate::operations::Operations>,
    pub(super) samples: bool,
    pub(super) drop_result: Option<transfer::DropResult>,
    pub(super) external_result: Option<HostResult<crate::operations::Outcome>>,
    pub(super) drop_focus: transfer::DropFocus,
    pub(super) was_shown: bool,
    pub(super) suspended: bool,
    pub(super) revision: u64,
}

impl State {
    pub(super) fn new(
        hwnd: HWND,
        initial: Vec<Item>,
        mut source: Source,
        layout: Layout,
        record: Option<LayoutRecord>,
        samples: bool,
        presentation: Presentation,
    ) -> HostResult<Self> {
        let Presentation {
            layered,
            restricted,
            dialog_owner,
        } = presentation;
        let layer = source.layer;
        let mut rows = source.initial(initial)?;
        if layered && !layer {
            rows.sort_by_cached_key(|r| (r.item.name.to_lowercase(), r.item.source.clone()));
        }
        let (checkboxes, thumbnails) = if layer {
            shell::live_preferences()
        } else {
            (true, true)
        };
        let (list, desktop) = if layer {
            Listing::native_desktop(
                rows,
                &mut source,
                &shell::native::read()?,
                &layout,
                checkboxes,
                restricted,
            )?
        } else {
            let list = Listing::collect(rows);
            let view = record.as_ref().map(LayoutRecord::view).unwrap_or_default();
            let mut desktop = Desktop::listed(list.rows(&source, samples, true), view);
            layout.reflow(list.items(), checkboxes, &mut desktop)?;
            if let Some(record) = record {
                desktop.restore(&record)?;
            }
            (list, desktop)
        };
        let mut canvas = Canvas::new(layout.bounds, background(layered))?;
        canvas.contrast = crate::render::Contrast::detect();
        let mut images = match (restricted, layer) {
            (true, false) => Images::stock()?,
            (true, true) => Images::review(list.bindings(&source), thumbnails)?,
            (false, _) => Images::bound(list.bindings(&source), thumbnails)?,
        };
        if layer {
            images.watch_bin(restricted);
        }
        Ok(Self {
            source,
            layered,
            listing: list,
            generation: 1,
            folder_sizes: Default::default(),
            browser: Default::default(),
            refresh_epoch: Instant::now(),
            refresh: Default::default(),
            hwnd,
            desktop,
            canvas,
            images,
            layout,
            checkboxes,
            settings_open: false,
            grid_preview: None,
            shelf: None,
            profiles: None,
            single_click: !restricted && shell::single_click(),
            focused: false,
            mouse: mouse::Mouse::default(),
            session: None,
            inbound_fixture: None,
            files: Rc::new(crate::operations::Operations::new(
                dialog_owner,
                layer && !restricted,
            )?),
            samples,
            drop_result: None,
            external_result: None,
            drop_focus: Default::default(),
            was_shown: false,
            suspended: false,
            revision: 0,
        })
    }

    pub(super) fn poll_folder_sizes(&mut self, active: bool, now: Instant) -> bool {
        self.folder_sizes.poll(
            &mut self.desktop,
            &self.listing,
            active,
            now,
            &mut self.browser,
            &self.canvas,
        )
    }

    pub(crate) fn items(&self) -> &[Item] {
        self.listing.items()
    }

    pub(super) fn listing(&self) -> &Listing {
        &self.listing
    }

    pub(super) fn source(&self) -> &Source {
        &self.source
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    // Only a directory read changes the watched source and invalidates the
    // worker baseline. A copy fixture has neither watchers nor workers.
    fn install_listing(&mut self, listing: Listing, read: Option<Source>) -> u64 {
        self.grid_preview = None;
        self.canvas.grid_motion = None;
        self.listing = listing;
        if let Some(source) = read {
            self.source = source;
            self.refresh.relisted();
        }
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    pub(super) fn apply_labels(&mut self, prefs: &crate::settings::Preferences) -> AppResult<()> {
        self.layout.apply_labels(
            self.listing.items(),
            &mut self.desktop,
            &prefs.label_font,
            prefs.show_labels,
        )
    }

    pub(super) fn point(&self, client: Point) -> Point {
        Point {
            x: client.x + self.layout.bounds.left,
            y: client.y + self.layout.bounds.top,
        }
    }

    pub(super) fn selection(&self) -> Vec<OsString> {
        self.desktop
            .selection()
            .map(|id| self.items()[id].source.clone())
            .collect()
    }

    pub fn placeholder(&self, id: usize) -> bool {
        self.source
            .placeholder(&self.items()[id].source, self.listing.version(id))
    }

    pub(crate) fn bind(&self, id: usize) -> Bound {
        self.listing.bind(&self.source, id)
    }

    pub(crate) fn root(&self) -> Bound {
        self.source.root.clone()
    }

    pub(crate) fn sync_status(&self) -> (u64, bool) {
        (self.generation, self.source.incomplete())
    }

    pub(super) fn targets(&self) -> Vec<Bound> {
        self.desktop.selection().map(|id| self.bind(id)).collect()
    }

    pub(super) fn session(&self) -> AppResult<Option<Rc<crate::live::Session>>> {
        self.session
            .as_ref()
            .map(|weak| weak.upgrade().ok_or_else(|| "图标会话已结束".to_string()))
            .transpose()
    }

    fn refresh_visuals(&mut self, same_rows: bool, thumbnails: Option<bool>) -> AppResult<()> {
        // A relist already measured all rows. With an unchanged catalog the
        // configured font can be identical while its Windows defaults changed.
        if same_rows {
            self.layout
                .refresh_labels(self.listing.items(), &mut self.desktop)?;
        }
        self.canvas.refresh_labels();
        self.images.refresh(thumbnails);
        Ok(())
    }

    pub fn resize(&mut self, layout: Layout) -> HostResult<()> {
        if self.layout == layout {
            return Ok(());
        }
        let mut replacement = Canvas::new(layout.bounds, background(self.layered))?;
        replacement.contrast = self.canvas.contrast;
        replacement.icons = self.canvas.icons.clone();
        replacement.label_style = self.canvas.label_style;
        self.cancel_press();
        self.remember_profile();
        layout.reflow(self.listing.items(), self.checkboxes, &mut self.desktop)?;
        self.canvas = replacement;
        self.layout = layout;
        self.switch_profile();
        Ok(())
    }
}

impl Surface {
    pub(super) fn install_read(
        &self,
        read: refresh::Read,
        ticket: Ticket,
        outcome: Option<&crate::operations::Outcome>,
    ) -> HostResult<()> {
        let refresh::Read {
            source,
            rows,
            watch,
        } = read;
        let refresh = ticket.kind == Kind::Refresh;
        let force = ticket.forced();
        let thumbnails = (refresh && source.layer && !crate::session::isolated())
            .then(|| shell::live_preferences().1);
        // Retire invalid history before merging offline rows, even when
        // the rendered model is unchanged. A later namesake cannot revive it.
        self.files.observe_history(&rows);
        let changed = source.origin_changed(&self.state.borrow().source);
        let replacement = if !self.activity.closed()
            && (changed || !self.check_watch_ready() || force && source.incomplete())
        {
            if force {
                Some(Watch::new(self.hwnd, &source))
            } else {
                watch.map(|prepared| prepared.attach(self.hwnd))
            }
        } else {
            None
        };
        // Registration may dispatch messages. Check the ticket again before
        // swapping watches; deregister only after releasing the state borrow.
        let _retired;
        let mut s = self.state.borrow_mut();
        if !s.accept_read(ticket, self.activity.closed() || self.controller.active()) {
            return Ok(());
        }
        _retired = replacement.and_then(|watch| self.watch.replace(Some(watch)));
        let Some((list, plan)) = source.transition(changed, &s.listing, rows) else {
            if refresh {
                s.refresh_visuals(true, thumbnails)?;
            }
            s.images.rescan_bin(force);
            drop(s);
            if refresh {
                self.redraw();
            }
            return Ok(());
        };
        let mut next = s
            .desktop
            .relisted(list.rows(&source, s.samples, false), plan.layout())?;
        if let Err(error) = s.layout.reflow(list.items(), s.checkboxes, &mut next) {
            drop(s);
            // A stale generation must not stay interactive. This one path
            // covers background scans, F5 and rescans after a disk commit.
            let mut error = HostError::from(error);
            if let HostError::Capacity(reason) = &mut error {
                if let Some(outcome) = outcome {
                    reason.push('；');
                    reason.push_str(&Self::file_summary(outcome));
                } else if !self.activity.running(Mode::Rescan) {
                    reason.push_str("，请先核对文件变动");
                }
                self.fail(error.clone());
            }
            return Err(error);
        }
        s.desktop.replace(next, plan.layout())?;
        s.images.replace(list.bindings(&source), plan.images());
        if refresh {
            s.refresh_visuals(false, thumbnails)?;
        }
        s.images.rescan_bin(force);
        let baseline = changed || source.incomplete() || s.source.incomplete();
        let generation = s.install_listing(list, Some(source));
        s.queue_arrivals(
            plan.layout(),
            !baseline && self.settings.automatic_collection(),
        );
        drop(s);
        self.publish(Event::CatalogInstalled {
            generation,
            mapping: plan.layout(),
        })
    }
}

impl Window {
    // Reflow only the independently verified manifest. No directory
    // discovery, thumbnail requests or clipboard state in this mode.
    pub(crate) fn refresh_pair(&self, pair: &Pair) -> AppResult<()> {
        if self.controls != Controls::CopyFixture || self.activity.closed() {
            return Err("投放检查窗口已失效".into());
        }
        pair.verify()?;
        let (mut source, layer) = {
            let s = self.state.borrow();
            (s.source.clone(), s.layered)
        };
        let list = Listing::collect(source.initial(pair.items(layer))?);
        if list.items().iter().any(|i| {
            std::path::Path::new(&i.source).parent() != Some(std::path::Path::new(&source.dir))
        }) {
            return Err("检查窗口与样本不符".into());
        }
        let mut state = self.state.borrow_mut();
        let mapping = state.listing.mapping_to(&list);
        let mut next = Desktop::listed(list.rows(&source, false, false), state.desktop.view());
        state
            .layout
            .reflow(list.items(), state.checkboxes, &mut next)?;
        state.desktop.replace(next, &mapping)?;
        state.install_listing(list, None);
        drop(state);
        self.paint(None)?;
        self.redraw();
        self.check_error()
    }
}
