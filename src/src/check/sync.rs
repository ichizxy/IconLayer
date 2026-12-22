//! Generated root pairs, a controlled namespace and private HWNDs.
//! The oracle enumerates the disk directly; it never calls Source::read,
//! snapshot::mapping or the production display-name filters.
use super::*;
mod hardlinks;
use crate::{
    fixture,
    model::Mods,
    ole::{Hit, Host},
    pixels::Image,
    snapshot::Bound,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs::{self, File},
    io::Write,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::PathBuf,
};
use windows::Win32::{
    Storage::FileSystem::*,
    UI::Input::KeyboardAndMouse::{GetFocus, VK_F5},
};

const COMPUTER: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
const SAME: &str = "同名.txt";
const PHOTO_NAME: &str = "色.png";
const FOLDER: &str = "公共目录";
const RED: u32 = 0xffe22020;
const BLUE: u32 = 0xff2040ec;

fn io(e: std::io::Error) -> String {
    format!("fixture io: {:?}", e.kind())
}

fn put(path: &Path, data: &[u8]) -> AppResult<()> {
    File::create_new(path)
        .and_then(|mut file| file.write_all(data))
        .map_err(io)
}

fn listing(path: &Path) -> AppResult<BTreeSet<PathBuf>> {
    fs::read_dir(path)
        .map_err(io)?
        .map(|e| e.map(|e| e.path()).map_err(io))
        .collect()
}

fn picture(path: &Path, color: u32) -> AppResult<()> {
    Image {
        w: 192,
        h: 192,
        data: vec![color; 192 * 192],
    }
    .write(File::create_new(path).map_err(io)?)
}

// Compare the disk objects, not two production Stamps. Never keep an open
// child handle across a rename of the containing directory on Windows.
fn file_id(path: &Path) -> AppResult<(u64, [u8; 16])> {
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
        .map_err(io)?;
    let mut id = FILE_ID_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&mut id as *mut FILE_ID_INFO).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .map_err(|_| "fixture file identity unavailable")?;
    Ok((id.VolumeSerialNumber, id.FileId.Identifier))
}

struct Suite<'a> {
    p: Probe<'a>,
    primary: PathBuf,
    public: PathBuf,
    color: Cell<u32>,
    folder: RefCell<Option<(Rect, Vec<u32>)>>,
    computer: bool,
}

impl<'a> Suite<'a> {
    fn new(dir: &'a Path) -> AppResult<Self> {
        let primary = dir.join("primary");
        let public = dir.join("public");
        fs::create_dir(&primary).map_err(io)?;
        fs::create_dir(&public).map_err(io)?;
        put(&primary.join(SAME), b"primary")?;
        put(&public.join(SAME), b"public")?;
        put(&primary.join("A.txt"), b"hardlink")?;
        fs::hard_link(primary.join("A.txt"), primary.join("B.txt")).map_err(io)?;
        put(&primary.join("换.txt"), b"old")?;
        put(&public.join("留.txt"), b"original")?;
        fs::create_dir(public.join(FOLDER)).map_err(io)?;
        picture(&primary.join(PHOTO_NAME), RED)?;
        for (name, attr) in [
            ("隐.txt", FILE_ATTRIBUTE_HIDDEN),
            ("护.txt", FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM),
            ("系.txt", FILE_ATTRIBUTE_SYSTEM),
        ] {
            File::options()
                .write(true)
                .create_new(true)
                .attributes(attr.0)
                .open(primary.join(name))
                .map_err(io)?;
        }
        let computer = Item {
            name: "此电脑".into(),
            source: COMPUTER.into(),
        };
        let overlap = Item {
            name: SAME.into(),
            source: primary.join(SAME).into_os_string(),
        };
        let alias = Item {
            name: "重复项".into(),
            source: COMPUTER.to_ascii_lowercase().into(),
        };
        let window = Window::isolated_roots(&primary, &public, vec![computer, overlap, alias])?;
        window.state.borrow_mut().single_click = false;
        let p = Probe { window, dir };
        p.show()?;
        let (w, h) = {
            let state = p.window.state.borrow();
            (state.canvas.dib.w, state.canvas.dib.h)
        };
        let dpi = p.frames().first().ok_or("no fixture frames")?.dpi;
        println!(
            r#"{{"sync":"environment","os":"{}","arch":"{}","version":"{}","canvas":[{w},{h}],"dpi":{dpi},"roots":["primary","public","redirected","alias-a","alias-b"],"namespace":"controlled","simulated":["watch-loss","offline-root","input","known-folder-resolver"],"not_tested":["real-desktop","cloud","ACL","system-redirection"]}}"#,
            std::env::consts::OS,
            std::env::consts::ARCH,
            env!("CARGO_PKG_VERSION")
        );
        Ok(Self {
            p,
            primary,
            public,
            color: Cell::new(RED),
            folder: RefCell::new(None),
            computer: true,
        })
    }

    fn id(&self, path: &Path) -> AppResult<usize> {
        self.p
            .window
            .state
            .borrow()
            .items()
            .iter()
            .position(|item| item.source == path.as_os_str())
            .ok_or("missing fixture object".into())
    }

    fn slot(&self, path: &Path) -> AppResult<Rect> {
        let id = self.id(path)?;
        self.p
            .frames()
            .into_iter()
            .find(|f| f.id == id && !f.ghost)
            .map(|f| f.icon)
            .ok_or("missing fixture frame".into())
    }

    fn selected(&self, path: Option<&Path>) -> AppResult<()> {
        let expected = path.map(|x| self.id(x)).transpose()?;
        let state = self.p.window.state.borrow();
        verify!(state.desktop.selection().eq(expected));
        verify!(state.desktop.selection_anchor() == expected);
        verify!(
            self.p
                .frames()
                .iter()
                .all(|f| { f.focused == (Some(f.id) == expected) && f.selected == f.focused })
        );
        Ok(())
    }

    fn status(&self) -> (u64, bool) {
        self.p.window.state.borrow().sync_status()
    }

    fn f5(&self) {
        self.p.send(WM_KEYDOWN, VK_F5.0 as usize, 0);
    }

    fn pump(&self, millis: u64) -> AppResult<()> {
        let start = Instant::now();
        self.p
            .pump_until(|| start.elapsed() >= Duration::from_millis(millis))
    }

    // While disconnected, the authorized listing lives under parked, never
    // under the unrelated directory that may now occupy the logical name.
    fn settle(&self, offline: bool) -> AppResult<()> {
        self.catalog(offline.then_some(self.public.as_path()))
    }

    fn catalog(&self, offline: Option<&Path>) -> AppResult<()> {
        let mut disk = BTreeMap::new();
        if self.computer {
            disk.insert(PathBuf::from(COMPUTER), String::from("此电脑"));
        }
        for root in [&self.primary, &self.public] {
            let physical = if offline == Some(self.public.as_path()) && root == &self.public {
                self.p.dir.join("parked")
            } else {
                root.clone()
            };
            for entry in fs::read_dir(physical).map_err(io)? {
                let entry = entry.map_err(io)?;
                let attrs = entry.metadata().map_err(io)?.file_attributes();
                if attrs & FILE_ATTRIBUTE_HIDDEN.0 == 0 {
                    let name = entry.file_name();
                    disk.insert(root.join(&name), name.to_string_lossy().into_owned());
                }
            }
        }
        self.p.pump_until(|| {
            let state = self.p.window.state.borrow();
            state.sync_status().1 == offline.is_some()
                && state.items().len() == disk.len()
                && state
                    .items()
                    .iter()
                    .all(|i| disk.get(Path::new(&i.source)) == Some(&i.name))
        })?;
        let state = self.p.window.state.borrow();
        let frames = state.desktop.frames();
        verify!(frames.len() == disk.len());
        for f in &frames {
            let item = state.items().get(f.id).ok_or("extra display row")?;
            let path = Path::new(&item.source);
            verify!(disk.remove(path).as_ref() == Some(&item.name));
            verify!(!f.ghost && !f.clipped && f.lines.concat() == item.name);
            for point in [center(f.icon), center(f.label)] {
                verify!(
                    state.canvas.bounds.contains(point) && state.desktop.hit(point) == Some(f.id)
                );
            }
            let authorized = !offline.is_some_and(|dir| path.starts_with(dir));
            verify!(state.bind(f.id).validate().is_ok() == authorized);
        }
        verify!(disk.is_empty());
        Ok(())
    }

    // Query the same host path as an internal drag. Never initiate DoDragDrop.
    fn drag(&self, authorized: bool) -> AppResult<()> {
        let state = &self.p.window.state;
        let start = center(self.slot(&self.public.join(SAME))?);
        let folder = self.public.join(FOLDER);
        let at = center(self.slot(&folder)?);
        let client = {
            let mut s = state.borrow_mut();
            s.desktop.down(start, Mods::default());
            s.desktop.move_to(at);
            verify!(s.desktop.dragging());
            Point {
                x: at.x - s.canvas.bounds.left,
                y: at.y - s.canvas.bounds.top,
            }
        };
        let hit = state.hit(client, true);
        let commit = state.can_commit();
        state.borrow_mut().desktop.cancel();
        verify!(commit == authorized);
        verify!(
            hit == if authorized {
                Hit::Shell(folder.into_os_string())
            } else {
                Hit::Reject
            }
        );
        Ok(())
    }

    // Inspect actual painted pixels as well as the image cache. The fixture
    // fills the entire thumbnail, leaving the center independent of borders.
    fn painted(&self, sample: &Cell<u32>) -> AppResult<()> {
        let path = self.primary.join(PHOTO_NAME);
        let id = self.id(&path)?;
        let icon = self.slot(&path)?;
        let folder = self.public.join(FOLDER);
        let row = self.id(&folder)?;
        let rect = self.slot(&folder)?;
        let mut s = self.p.window.state.borrow_mut();
        verify!(s.images.kind(id, icon.right - icon.left) == Some(Kind::Thumbnail));
        let offline = s.sync_status().1;
        verify!(matches!(
            s.images.kind(row, rect.right - rect.left),
            Some(Kind::Icon | Kind::Thumbnail)
        ));
        let at = center(icon);
        let area = s.canvas.bounds;
        let w = s.canvas.dib.w;
        let frames = s.desktop.frames();
        let pixels = s.canvas.dib.pixels();
        let pixel = |x: i32, y: i32| pixels[((y - area.top) * w + x - area.left) as usize];
        let rgb = pixel(at.x, at.y);
        sample.set(rgb & 0xffffff);
        verify!(near(rgb, self.color.get()));
        let mut patch = Vec::new();
        for y in rect.top..rect.bottom {
            patch.extend((rect.left..rect.right).map(|x| pixel(x, y)));
        }
        if offline {
            verify!(self.folder.borrow().as_ref() == Some(&(rect, patch)));
        } else {
            self.folder.replace(Some((rect, patch)));
        }
        for frame in frames {
            let r = frame.label;
            verify!(area.contains(Point {
                x: r.left,
                y: r.top
            }));
            verify!(r.right <= area.right && r.bottom <= area.bottom);
            verify!(
                (r.top..r.bottom).any(|y| (r.left..r.right).any(|x| near(pixel(x, y), 0xffffff)))
            );
        }
        Ok(())
    }

    fn case(
        &self,
        name: &str,
        expected: &str,
        check: impl FnOnce() -> AppResult<()>,
    ) -> AppResult<()> {
        let start = Instant::now();
        let sample = Cell::new(0);
        let file = format!("{name}.png");
        let record = || {
            check()?;
            self.p.no_error()?;
            self.p.ready()?;
            verify!(unsafe { GetFocus() } == self.p.window.hwnd);
            self.p.capture(&file)?;
            self.painted(&sample)?;
            self.p.no_error()
        };
        let result = record();
        if result.is_err()
            && !self.p.dir.join(&file).exists()
            && self.p.window.check_error().is_ok()
        {
            let _ = self.p.capture(&file);
        }
        let (generation, offline) = self.status();
        let state = self.p.window.state.borrow();
        let frames = self.p.frames();
        let anchor = state.desktop.selection_anchor();
        let focus = frames.iter().find(|f| f.focused).map(|f| f.id);
        let (status, reason) = match &result {
            Ok(()) => ("pass", ""),
            Err(e) if e == "fixture root alias unsupported" => ("blocked", e.as_str()),
            Err(e) if e.starts_with("HWND check failed") || e.starts_with("fixture ") => {
                ("fail", e.as_str())
            }
            Err(e) if e.contains("6 秒") => ("fail", "disk and view diverged after 6 seconds"),
            Err(_) => ("fail", "object, window or image unavailable"),
        };
        let evidence = if self.p.dir.join(&file).is_file() {
            format!(
                "target/{}/{}",
                self.p.dir.file_name().unwrap().to_string_lossy(),
                file
            )
        } else {
            String::new()
        };
        println!(
            r#"{{"sync":"{name}","expected":"{expected}","actual":{{"generation":{generation},"offline":{offline},"items":{},"frames":{},"selected":{:?},"anchor":{:?},"focus":{:?},"thumbnail_rgb":"{:06x}"}},"ms":{},"status":"{status}","reason":{reason:?},"evidence":"{evidence}"}}"#,
            state.items().len(),
            frames.len(),
            self.p.selected(),
            anchor.as_slice(),
            focus.as_slice(),
            sample.get(),
            start.elapsed().as_millis()
        );
        result.map_err(|_| format!("sync: {name} failed"))
    }
}

fn near(a: u32, b: u32) -> bool {
    a.to_be_bytes()[1..]
        .iter()
        .zip(&b.to_be_bytes()[1..])
        .all(|(a, b)| a.abs_diff(*b) < 40)
}

impl Suite<'_> {
    fn changes(&self) -> AppResult<()> {
        let own = self.primary.join(SAME);
        let shared = self.public.join(SAME);
        let link = self.primary.join("A.txt");
        let peer = self.primary.join("B.txt");
        self.case(
            "union",
            "10 distinct rows, 2 namesakes, 2 hard links, one computer, hide hidden and protected",
            || {
                self.settle(false)?;
                verify!(self.p.frames().len() == 10);
                verify!(file_id(&own)? != file_id(&shared)?);
                verify!(fs::read(&own).map_err(io)? != fs::read(&shared).map_err(io)?);
                verify!(file_id(&link)? == file_id(&peer)?);
                self.p.click(self.id(&shared)?, 0);
                self.selected(Some(&shared))
            },
        )?;
        self.case(
            "noop",
            "F5 preserves generation, all frames, focus and anchor",
            || {
                let before = (self.status(), self.p.frames());
                self.f5();
                self.pump(260)?;
                self.settle(false)?;
                verify!(before == (self.status(), self.p.frames()));
                self.selected(Some(&shared))
            },
        )?;
        let added = self.primary.join("新.txt");
        let renamed = self.primary.join("改.txt");
        self.case("add", "external create, public selection unchanged", || {
            put(&added, b"first")?;
            self.settle(false)?;
            self.selected(Some(&shared))
        })?;
        self.p.click(self.id(&added)?, 0);
        let slot = self.slot(&added)?;
        let old = file_id(&added)?;
        self.case(
            "rename",
            "same disk object, grid, selection and focus",
            || {
                fs::rename(&added, &renamed).map_err(io)?;
                self.settle(false)?;
                verify!(old == file_id(&renamed)? && self.slot(&renamed)? == slot);
                self.selected(Some(&renamed))
            },
        )?;
        self.case(
            "write",
            "same object, new version, old command invalid",
            || {
                let generation = self.status().0;
                let bound = self.p.window.state.borrow().bind(self.id(&renamed)?);
                File::options()
                    .append(true)
                    .open(&renamed)
                    .and_then(|mut file| file.write_all(b" revised"))
                    .map_err(io)?;
                verify!(file_id(&renamed)? == old && bound.validate().is_err());
                self.p.pump_until(|| self.status().0 > generation)?;
                self.settle(false)?;
                verify!(self.slot(&renamed)? == slot);
                self.selected(Some(&renamed))
            },
        )?;
        self.case("delete", "selected object gone, no ghost or anchor", || {
            fs::remove_file(&renamed).map_err(io)?;
            self.settle(false)?;
            verify!(!renamed.try_exists().map_err(io)?);
            self.selected(None)
        })?;
        self.case(
            "reappear",
            "new file at deleted name gets no selection",
            || {
                put(&renamed, b"second")?;
                self.settle(false)?;
                verify!(old != file_id(&renamed)?);
                self.selected(None)
            },
        )?;
        self.case(
            "hardlink",
            "rename one hard link, keep both distinct grid positions",
            || {
                let renamed = self.primary.join("C.txt");
                self.p.click(self.id(&link)?, 0);
                let (a, b) = (self.slot(&link)?, self.slot(&peer)?);
                fs::rename(&link, &renamed).map_err(io)?;
                self.settle(false)?;
                verify!(file_id(&renamed)? == file_id(&peer)?);
                verify!(self.slot(&renamed)? == a && self.slot(&peer)? == b);
                self.selected(Some(&renamed))
            },
        )
    }

    fn pressed(&self) -> AppResult<()> {
        self.case(
            "pressed",
            "frozen press; stale activation rejected before Shell; replacement unselected",
            || {
                let file = self.primary.join("换.txt");
                let old = file_id(&file)?;
                let point = center(self.slot(&file)?);
                let id = self.id(&file)?;
                let status = self.status();
                let bound = self.p.window.state.borrow().bind(id);
                bound.validate()?;
                // The isolated witness gate has no executable registered here. A
                // gate refusal is not the stale-binding failure we require.
                verify!(isolated());
                self.p.mouse(WM_LBUTTONDBLCLK, point, 1);
                verify!(unsafe { GetCapture() } == self.p.window.hwnd);
                fs::rename(&file, self.p.dir.join("old.txt")).map_err(io)?;
                put(&file, b"replacement")?;
                verify!(old != file_id(&file)?);
                self.f5();
                self.pump(350)?;
                verify!(self.status() == status && self.p.window.state.borrow().bind(id) == bound);
                self.selected(Some(&file))?;
                let refusal = bound
                    .validate()
                    .err()
                    .ok_or("fixture stale target accepted")?;
                self.p.mouse(WM_LBUTTONUP, point, 0);
                verify!(matches!(refusal, crate::failure::HostError::StaleItem(_)));
                verify!(self.p.window.last_error.take() == Some(refusal));
                verify!(unsafe { GetCapture() } != self.p.window.hwnd);
                self.p.pump_until(|| self.status().0 > status.0)?;
                self.settle(false)?;
                verify!(fs::read(&file).map_err(io)? == b"replacement");
                self.selected(None)
            },
        )
    }

    fn burst(&self) -> AppResult<()> {
        let shared = self.public.join(SAME);
        self.p.click(self.id(&shared)?, 0);
        let slot = self.slot(&shared)?;
        self.case(
            "burst",
            "coalesced two-root create, rename, delete, reversed reuse",
            || {
                let before = self.status().0;
                for i in 0..18 {
                    let root = if i % 2 == 0 {
                        &self.public
                    } else {
                        &self.primary
                    };
                    let first = root.join(format!("n{i}.txt"));
                    let second = root.join(format!("r{i}.txt"));
                    put(&first, b"batch")?;
                    fs::rename(&first, &second).map_err(io)?;
                    if i % 3 == 0 {
                        fs::rename(second, first).map_err(io)?;
                    } else {
                        fs::remove_file(second).map_err(io)?;
                    }
                }
                self.settle(false)?;
                self.pump(350)?;
                verify!(self.status().0 == before + 1 && self.slot(&shared)? == slot);
                self.selected(Some(&shared))
            },
        )?;
        self.case(
            "watch-loss",
            "drop both watchers, rebuild and converge without F5",
            || {
                verify!(self.p.window.check_watch_ready());
                self.p.window.check_drop_watch()?;
                verify!(!self.p.window.check_watch_ready());
                put(&self.public.join("补.txt"), b"after-loss")?;
                self.settle(false)?;
                self.p.pump_until(|| self.p.window.check_watch_ready())?;
                self.selected(Some(&shared))
            },
        )?;
        self.case(
            "watch-next",
            "later primary change observed without F5",
            || {
                put(&self.primary.join("续.txt"), b"after-restart")?;
                self.settle(false)?;
                verify!(self.slot(&shared)? == slot);
                self.selected(Some(&shared))
            },
        )
    }

    fn reconnect(&self) -> AppResult<()> {
        let shared = self.public.join(SAME);
        let slot = self.slot(&shared)?;
        let old = file_id(&shared)?;
        let parked = self.p.dir.join("parked");
        let original = self.p.window.state.borrow().bind(self.id(&shared)?);
        self.drag(true)?;
        self.case(
            "offline",
            "public grid retained, operations disabled, primary still updates",
            || {
                fs::rename(&self.public, &parked).map_err(io)?;
                put(&self.primary.join("在.txt"), b"primary-online")?;
                self.settle(true)?;
                verify!(self.slot(&shared)? == slot && original.validate().is_err());
                self.drag(false)?;
                self.selected(Some(&shared))
            },
        )?;
        self.case(
            "impostor",
            "replacement root rejected even with matching leaf identity",
            || {
                fs::create_dir(&self.public).map_err(io)?;
                fs::hard_link(parked.join(SAME), &shared).map_err(io)?;
                fs::create_dir(self.public.join(FOLDER)).map_err(io)?;
                put(&self.public.join("留.txt"), b"other")?;
                put(&self.public.join("假.txt"), b"never-show")?;
                verify!(old == file_id(&shared)? && original.validate().is_err());
                self.f5();
                self.pump(400)?;
                self.settle(true)?;
                verify!(self.slot(&shared)? == slot);
                self.drag(false)?;
                self.selected(Some(&shared))
            },
        )?;
        self.case(
            "reconnect",
            "original root and selection restored, new entry visible, operations allowed",
            || {
                fs::rename(&self.public, self.p.dir.join("impostor")).map_err(io)?;
                put(&parked.join("回.txt"), b"reappeared")?;
                fs::rename(&parked, &self.public).map_err(io)?;
                self.settle(false)?;
                self.p.pump_until(|| self.p.window.check_watch_ready())?;
                verify!(old == file_id(&shared)? && self.slot(&shared)? == slot);
                original.validate()?;
                self.drag(true)?;
                self.selected(Some(&shared))
            },
        )
    }

    fn thumbnail(&self) -> AppResult<()> {
        self.case(
            "image",
            "red to blue on F5, second size requested across generations",
            || {
                let photo = self.primary.join(PHOTO_NAME);
                let old = file_id(&photo)?;
                let before = self.status().0;
                let size = 197;
                let id = self.id(&photo)?;
                let state = &self.p.window.state;
                picture(&self.p.dir.join("blue.png"), BLUE)?;
                // Do not poll until after F5. Actual worker completion ordering
                // is nondeterministic; the image queue test forces a late result.
                verify!(state.borrow().images.kind(id, size).is_none());
                state.borrow_mut().images.get(id, size);
                fs::rename(&photo, self.p.dir.join("red.png")).map_err(io)?;
                fs::rename(self.p.dir.join("blue.png"), &photo).map_err(io)?;
                self.color.set(BLUE);
                self.f5();
                verify!(self.status().0 == before + 1 && old != file_id(&photo)?);
                let id = self.id(&photo)?;
                state.borrow_mut().images.get(id, size);
                self.p.pump_until(|| {
                    let mut s = state.borrow_mut();
                    s.images.poll();
                    s.images.kind(id, size).is_some()
                })?;
                self.pump(300)?;
                {
                    let mut s = state.borrow_mut();
                    s.images.poll();
                    verify!(s.images.kind(id, size) == Some(Kind::Thumbnail));
                    let image = s.images.get(id, size);
                    verify!(near(
                        image.data[((image.h / 2) * image.w + image.w / 2) as usize],
                        BLUE
                    ));
                }
                self.settle(false)?;
                self.selected(Some(&self.public.join(SAME)))
            },
        )
    }

    // Inject only the Known Folder resolver result, never a system setting.
    // Exercise the actual application command against the captured root.
    fn redirect(&mut self) -> AppResult<()> {
        use crate::menu::create::{Kind::Text, in_directory};
        let a = self.primary.clone();
        let b = self.p.dir.join("redirected");
        let selected = a.join(SAME);
        let slot = self.slot(&selected)?;
        let shared = self.slot(&self.public.join(SAME))?;
        self.p.click(self.id(&selected)?, 0);
        let old = self.p.window.state.borrow().root();
        verify!(old.source == a.as_os_str());
        drop(old.lock_directory()?);
        let id = self.id(&selected)?;
        let stale = self.p.window.state.borrow().bind(id);
        stale.validate()?;
        let before = listing(&a)?;
        let blocked = || {
            let current = self.p.window.state.borrow().root();
            let held = in_directory(Text("txt"), &old);
            verify!(listing(&a)? == before && held.is_err());
            verify!(old.validate().is_err() && old.lock_directory().is_err());
            verify!(current.validate().is_err() && current.lock_directory().is_err());
            verify!(
                stale.validate().is_err()
                    && self.p.window.state.borrow().bind(id).validate().is_err()
            );
            verify!(self.slot(&selected)? == slot && self.slot(&self.public.join(SAME))? == shared);
            self.selected(Some(&selected))
        };
        for (name, target) in [("unresolved", None), ("unavailable", Some(b.as_path()))] {
            self.case(
                name,
                "healthy A is stale, creation denied before and after F5",
                || {
                    self.p.window.check_redirect(target)?;
                    blocked()?;
                    self.f5();
                    self.catalog(Some(&a))?;
                    blocked()
                },
            )?;
        }
        self.primary = b.clone();
        self.case(
            "redirect",
            "B takes over; no inherited focus even for same hard link; exactly one create in B",
            || {
                fs::create_dir(&b).map_err(io)?;
                fs::hard_link(&selected, b.join(SAME)).map_err(io)?;
                verify!(file_id(&selected)? == file_id(&b.join(SAME))?);
                picture(&b.join(PHOTO_NAME), BLUE)?;
                self.settle(false)?;
                self.selected(None)?;
                verify!(self.slot(&self.public.join(SAME))? == shared);
                verify!(stale.validate().is_err() && in_directory(Text("txt"), &old).is_err());
                let root = self.p.window.state.borrow().root();
                verify!(root.source == b.as_os_str());
                drop(root.lock_directory()?);
                let made = in_directory(Text("txt"), &root)?;
                let expected = b.join("新建文本文档.txt");
                verify!(
                    made.source == expected.as_os_str()
                        && fs::read(&expected).map_err(io)?.is_empty()
                );
                verify!(listing(&a)? == before);
                verify!(
                    listing(&b)? == BTreeSet::from([b.join(SAME), b.join(PHOTO_NAME), expected])
                );
                self.settle(false)?;
                self.selected(None)
            },
        )
    }
}

// Start a second HWND with the two Known Folders at the same location.
// The on-disk files never move: only the public resolver changes.
fn aliases(dir: &Path) -> AppResult<()> {
    let a = dir.join("alias-a");
    let b = dir.join("alias-b");
    for root in [&a, &b] {
        fs::create_dir(root).map_err(io)?;
        fs::create_dir(root.join(FOLDER)).map_err(io)?;
        put(&root.join(SAME), b"separate object")?;
    }
    picture(&a.join(PHOTO_NAME), RED)?;
    put(&b.join("分.txt"), b"public only")?;
    let mine = a.join(SAME);
    let shared = b.join(SAME);
    verify!(file_id(&mine)? != file_id(&shared)?);
    let window = Window::isolated_roots(&a, &a, vec![])?;
    window.state.borrow_mut().single_click = false;
    let mut suite = Suite {
        p: Probe { window, dir },
        primary: a.clone(),
        public: a.clone(),
        color: Cell::new(RED),
        folder: RefCell::new(None),
        computer: false,
    };
    suite.p.show()?;
    suite.case(
        "shared-root",
        "both origins at A: three unique rows",
        || {
            suite.settle(false)?;
            verify!(suite.p.frames().len() == 3);
            suite.p.click(suite.id(&mine)?, 0);
            suite.selected(Some(&mine))
        },
    )?;
    let slot = suite.slot(&mine)?;
    let primary = suite.p.window.state.borrow().root();
    for name in ["split", "split-again"] {
        suite.public = b.clone();
        suite.case(
            name,
            "separate A and B: six rows, primary still valid",
            || {
                suite.p.window.check_public_redirect(Some(&b))?;
                suite.f5();
                suite.settle(false)?;
                primary.validate()?;
                verify!(suite.p.frames().len() == 6 && suite.slot(&mine)? == slot);
                verify!(suite.slot(&shared)? != slot);
                if name == "split" {
                    suite.selected(Some(&mine))?;
                    suite.p.click(suite.id(&shared)?, 0);
                    suite.selected(Some(&shared))
                } else {
                    suite.selected(None)
                }
            },
        )?;
        if name == "split" {
            let old = suite.p.window.state.borrow().bind(suite.id(&shared)?);
            old.validate()?;
            suite.public = a.clone();
            suite.case(
                "merge",
                "return both origins to A: no duplicate or stale B selection",
                || {
                    suite.p.window.check_public_redirect(Some(&a))?;
                    verify!(old.validate().is_err());
                    suite.f5();
                    suite.settle(false)?;
                    primary.validate()?;
                    verify!(suite.p.frames().len() == 3 && suite.slot(&mine)? == slot);
                    suite.selected(None)
                },
            )?;
        }
    }
    let alternate = dir.join("ALIAS-A");
    let link = a.join("硬链.txt");
    // The first (primary) spelling is the display/operation path. The
    // alternative is injected only after verifying the physical alias.
    suite.public = a.clone();
    suite.case(
        "case-alias",
        "same parent ID through different spellings, four exact leaves including both hard links",
        || {
            let parent = file_id(&a)?;
            if file_id(&alternate).ok() != Some(parent) {
                return Err("fixture root alias unsupported".into());
            }
            verify!(parent != file_id(&b)? && file_id(&mine)? == file_id(&alternate.join(SAME))?);
            fs::hard_link(&mine, &link).map_err(io)?;
            verify!(file_id(&mine)? == file_id(&alternate.join("硬链.txt"))?);
            suite.p.click(suite.id(&mine)?, 0);
            suite.p.window.check_public_redirect(Some(&alternate))?;
            suite.f5();
            verify!(suite.p.frames().len() == 4);
            suite.settle(false)?;
            verify!(suite.slot(&mine)? == slot && suite.slot(&link)? != slot);
            suite.selected(Some(&mine))
        },
    )?;
    suite.public = b.clone();
    suite.case(
        "case-split",
        "seven leaves after split, public namesake bound independently",
        || {
            suite.p.window.check_public_redirect(Some(&b))?;
            suite.f5();
            suite.settle(false)?;
            verify!(suite.p.frames().len() == 7);
            suite.selected(Some(&mine))?;
            let id = suite.id(&shared)?;
            let bound = suite.p.window.state.borrow().bind(id);
            verify!(bound.source == shared.as_os_str() && file_id(&mine)? != file_id(&shared)?);
            bound.validate()?;
            suite.p.click(id, 0);
            suite.selected(Some(&shared))
        },
    )
}

pub fn run() -> AppResult<()> {
    verify!(isolated());
    let dir = fixture::fresh_dir("sync")?;
    let _lease = Bound::directory(&dir)?.lock_directory()?;
    let mut suite = Suite::new(&dir).map_err(|_| {
        println!(r#"{{"sync":"setup","expected":"two roots and private HWND","actual":"unavailable","status":"fail","reason":"fixture or window initialization","evidence":""}}"#);
        "sync setup failed"
    })?;
    suite.changes()?;
    suite.pressed()?;
    suite.burst()?;
    suite.reconnect()?;
    suite.thumbnail()?;
    suite.redirect()?;
    drop(suite);
    println!(r#"{{"sync":"teardown","stage":"window_dropped"}}"#);
    aliases(&dir)?;
    hardlinks::run()?;
    println!(r#"{{"sync":"teardown","stage":"cases_returned"}}"#);
    Ok(())
}
