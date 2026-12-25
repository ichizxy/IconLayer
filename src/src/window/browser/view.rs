use super::*;

fn dp(dpi: u32, v: i32) -> i32 {
    (dpi as i32 * v + 48) / 96
}

impl Page {
    fn bar(&self, f: &PanelFrame, pointer: Option<Point>) -> Navigation {
        let mut nav = Navigation::default();
        let Some(folder) = &self.current else {
            return nav;
        };
        let bar = f.file_bar();
        let path = Path::new(&folder.path);
        let d = |n| dp(f.dpi, n);
        let mut x = bar.left;
        let mut push = |title: String, link, enabled, width: i32| {
            let right = (x + width).min(bar.right);
            let bounds = Rect {
                left: x,
                right,
                ..bar
            };
            if right > x {
                nav.buttons.push(Button {
                    title,
                    link,
                    enabled,
                    bounds,
                    hot: pointer.is_some_and(|p| bounds.contains(p)),
                });
            }
            x = right;
        };
        let narrow = bar.right - bar.left < d(200);
        let width = d(if narrow { 21 } else { 27 });
        let root = self.entry.as_ref().is_some_and(|e| e == folder);
        push(String::new(), Link::Back, !self.back.is_empty(), width);
        push(
            String::new(),
            Link::Forward,
            !self.forward.is_empty(),
            width,
        );
        push(
            String::new(),
            Link::Up,
            if self.config.confined && root {
                self.config.root.is_none()
            } else {
                path.parent().is_some()
            },
            width,
        );
        push(
            String::new(),
            Link::Home,
            self.config.root.as_ref() != Some(folder),
            width,
        );
        let room = (bar.right - bar.left - 4 * width).max(0);
        let mut crumbs = Vec::new();
        let mut left = room;
        for (n, parent) in path.ancestors().enumerate() {
            if self.config.confined
                && self
                    .entry
                    .as_ref()
                    .is_some_and(|e| !parent.starts_with(&e.path))
            {
                break;
            }
            let name = parent
                .file_name()
                .unwrap_or(parent.as_os_str())
                .to_string_lossy();
            let title = if n == 0 {
                name.into_owned()
            } else {
                format!("{name}  ›")
            };
            let ideal = d(12
                + title
                    .chars()
                    .map(|c| if c.is_ascii() { 7 } else { 13 })
                    .sum::<i32>());
            if n != 0 && (ideal > left || crumbs.len() >= 4) {
                break;
            }
            let take = ideal.min(left);
            crumbs.push((n, title, take));
            left -= take;
        }
        for (n, title, take) in crumbs.into_iter().rev() {
            push(
                title,
                if n == 0 {
                    Link::Retry
                } else {
                    Link::Ancestor(n)
                },
                true,
                if n == 0 { take + left } else { take },
            );
        }
        nav.message = if let Some(error) = self.error {
            error
        } else if self.data.is_none() {
            "正在读取…"
        } else if self.order.is_empty() {
            "此文件夹为空"
        } else {
            ""
        }
        .into();
        nav
    }

    pub(super) fn view(
        &mut self,
        panel: &PanelFrame,
        pointer: Option<Point>,
        images: &mut Images,
        focus: bool,
    ) -> DirectoryView {
        let mut f = panel.files(&self.order, self.offset, self.pan, pointer);
        if let Some(id) = self.reveal.take()
            && let Some(position) = self.order.iter().position(|&i| i == id)
        {
            let offset = f.file_scroll_to(position);
            if offset != f.file_offset().0 {
                f = panel.files(&self.order, offset, self.pan, pointer);
            }
        }
        self.offset = f.file_offset().0;
        if let Some(table) = f.details() {
            self.pan = table.offset;
        }
        let mut navigation = self.bar(&f, pointer);
        let mut cells = HashMap::with_capacity(f.slots.len());
        if let Some(data) = &self.data {
            for slot in &mut f.slots {
                let index = slot.id;
                let id = data.base + index;
                let name = &data.names[index];
                let hot = f.hot == Some(Part::Item(index));
                if hot {
                    navigation.hover = name.clone();
                }
                slot.id = id;
                images.directory_rows.insert(id, data.rows[index].clone());
                cells.insert(
                    id,
                    FileCell {
                        frame: Frame {
                            id,
                            dpi: f.dpi,
                            layer: Layer::Cell,
                            image_size: slot.image_size,
                            bounds: slot.bounds,
                            icon: slot.icon,
                            label: slot.label.unwrap_or(slot.bounds),
                            lines: slot.label.map(|_| vec![name.clone()]).unwrap_or_default(),
                            line_px: dp(f.dpi, f.style.font_size),
                            checkbox: None,
                            clipped: false,
                            focused: focus && self.cursor == Some(index),
                            selected: self.selected.contains(&index),
                            hot,
                            ghost: false,
                        },
                        item: data.items[index].clone(),
                        size: self.sizes.get(&index).copied(),
                    },
                );
            }
            if let Some(Part::Item(i)) = f.hot {
                f.hot = Some(Part::Item(data.base + i));
            }
        }
        DirectoryView {
            frame: f,
            navigation,
            cells,
        }
    }
}

impl State {
    pub(in crate::window) fn project_directories(&mut self) {
        self.sync_directories();
        self.canvas.directories.clear();
        self.images.directory_rows.clear();
        if self.browser.pages.is_empty() || !self.desktop.view().visible {
            return;
        }
        let hover = self
            .browser
            .pointer
            .and_then(|p| self.desktop.board.hit(p))
            .map(|h| h.panel);
        for f in self.desktop.board.frames().iter().filter(|f| !f.collapsed) {
            let Some(page) = self
                .browser
                .pages
                .get_mut(&f.active)
                .filter(|page| page.current.is_some())
            else {
                continue;
            };
            let pointer = self.browser.pointer.filter(|_| hover == Some(f.id));
            let mut view = page.view(
                f,
                pointer,
                &mut self.images,
                self.browser.focus == Some(f.active),
            );
            if let Some(press) = self.browser.press.as_ref().filter(|x| x.tab == f.active) {
                view.navigation.band = press.band;
            }
            self.canvas.directories.insert(f.active, view);
        }
    }
}

impl Browser {
    pub(in crate::window) fn measure(
        &mut self,
        canvas: &Canvas,
        service: &mut folders::Service,
        now: Instant,
    ) -> bool {
        let mut changed = false;
        for (&tab, view) in &canvas.directories {
            let f = &view.frame;
            let sorted = matches!(f.sort, Some(Sort::Size | Sort::SizeDescending));
            if !sorted && !(f.style.layout == Shape::Details && f.style.columns.shows(Sort::Size)) {
                continue;
            }
            let Some(page) = self.pages.get_mut(&tab) else {
                continue;
            };
            let Some(data) = &page.data else { continue };
            let mut update = false;
            for i in f.slots.iter().filter_map(|s| data.index(s.id)).chain(
                sorted
                    .then_some(data.directories.iter().copied())
                    .into_iter()
                    .flatten(),
            ) {
                let row = &data.rows[i];
                let Some(stamp) = row.version.filter(|s| s.is_directory() && s.local()) else {
                    continue;
                };
                let Some(size) = service.measure(Path::new(&row.source), stamp, now) else {
                    continue;
                };
                if let Some(size) = size {
                    update |= page.sizes.insert(i, size) != Some(size);
                } else {
                    update |= page.sizes.remove(&i).is_some();
                }
            }
            if sorted && update {
                page.reorder(f.sort);
            }
            changed |= update;
        }
        changed
    }
}
