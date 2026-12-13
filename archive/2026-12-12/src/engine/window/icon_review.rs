//! A single outstanding read keeps old Shell icon handlers out of the window
//! thread. COM objects are created, used and released in the worker apartment.
use super::*;
use std::{
    collections::VecDeque,
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
};
use windows::Win32::{
    Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory},
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
};

type Key = (usize, PathBuf);

#[derive(PartialEq, Eq)]
struct Source {
    path: PathBuf,
    filesystem: bool,
    badges: Appearances,
    size: i32,
}

impl Source {
    fn current(layer: &DesktopLayer, path: &Path) -> Option<Self> {
        let (filesystem, badges) = layer.host.review_source(path)?;
        Some(Self {
            path: path.into(),
            filesystem,
            badges,
            size: layer.state.model.borrow().profile.icon,
        })
    }

    fn read(&self) -> Result<Raster> {
        unsafe {
            OleInitialize(None)?;
        }
        struct Ole;
        impl Drop for Ole {
            fn drop(&mut self) {
                unsafe { OleUninitialize() };
            }
        }
        let _ole = Ole;
        let wic: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
        shell::catalogue_image(
            &self.path,
            self.size,
            &wic,
            self.badges,
            self.filesystem,
            || shell::drag_drop::resolve(&self.path),
        )
    }
}

pub(super) struct Review {
    queue: VecDeque<Key>,
    in_flight: Option<(Key, bool)>,
    send: Sender<Source>,
    done: Receiver<(Source, Option<Raster>)>,
}

impl Review {
    pub fn new() -> Result<Self> {
        Self::with_reader(Source::read)
    }

    fn with_reader(
        mut read: impl FnMut(&Source) -> Result<Raster> + Send + 'static,
    ) -> Result<Self> {
        let (send, requests) = mpsc::channel::<Source>();
        let (results, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("desktop-icon-review".into())
            .spawn(move || {
                for source in requests {
                    let image = read(&source).ok();
                    if results.send((source, image)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            queue: VecDeque::new(),
            in_flight: None,
            send,
            done,
        })
    }

    pub fn replace(&mut self, retained: Vec<Key>) {
        // A same-name replacement may have a different underlying object.
        if let Some((_, valid)) = &mut self.in_flight {
            *valid = false;
        }
        let mut needed: BTreeSet<_> = retained.into_iter().collect();
        self.queue.retain(|key| needed.remove(key));
        self.queue.extend(needed);
    }

    pub fn invalidate(&mut self, path: &Path) {
        if let Some(((_, current), valid)) = &mut self.in_flight
            && current == path
        {
            *valid = false;
        }
    }

    pub fn idle(&self) -> bool {
        self.queue.is_empty() && self.in_flight.is_none()
    }

    // Never wait for a Shell extension. Only completed pixels cross back to
    // the layer; a stale result is discarded without repainting.
    pub fn tick(&mut self, layers: &[DesktopLayer]) -> Result<Option<PathBuf>> {
        let mut failed = None;
        if self.in_flight.is_some() {
            let (source, image) = match self.done.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => return Err("图标复核线程已退出".into()),
            };
            let ((index, path), valid) = self.in_flight.take().unwrap();
            let layer = &layers[index];
            if valid && Source::current(layer, &path).as_ref() == Some(&source) {
                let mut model = layer.state.model.borrow_mut();
                match model.refresh_icon(&path, false, |_, _| {
                    image.ok_or_else(|| "图标暂不可用".into())
                }) {
                    Ok(true) => {
                        drop(model);
                        unsafe {
                            let _ = InvalidateRect(Some(layer.window.0), None, false);
                        }
                        layer.state.report();
                    }
                    Ok(false) => {}
                    Err(_) => failed = Some(path),
                }
            }
        }
        if let Some((index, path)) = self.queue.pop_front()
            && let Some(source) = Source::current(&layers[index], &path)
        {
            self.send.send(source).map_err(|_| "图标复核线程不可用")?;
            self.in_flight = Some(((index, path), true));
        }
        Ok(failed)
    }
}
