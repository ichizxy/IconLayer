//! A canvas owns one compositor. It receives only physical draw commands
//! and resolved textures, never a design ID, source handle or permission.
use std::sync::mpsc::{self, Receiver, TryRecvError};
use ui_core::material::{Backend, Background, Draw, Renderer, Target};
mod d3d;

#[cfg(test)]
thread_local! {
    // Count completed readbacks on the rendering thread, not requests or
    // adapter creation. A pure CPU trial must never report GPU work.
    pub(crate) static GPU_PATCHES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[derive(Default)]
pub(super) enum SurfaceDriver {
    #[default]
    Cpu,
    Lazy {
        auto: bool,
    },
    Starting(Receiver<windows::core::Result<d3d::Glass>>),
    Backend(Box<dyn Backend>),
    Failed,
}

impl SurfaceDriver {
    pub(super) fn desktop() -> Self {
        match std::env::var("ICON_LAYER_GPU").as_deref() {
            Ok("0") => Self::Cpu,
            Ok("1") => Self::Lazy { auto: false },
            _ => Self::Lazy { auto: true },
        }
    }

    pub(super) fn new(backend: Option<Box<dyn Backend>>) -> Self {
        backend.map_or(Self::Cpu, Self::Backend)
    }

    pub(super) fn needs_replay(&self) -> bool {
        matches!(self, Self::Failed)
    }

    pub(super) fn draw(
        &mut self,
        target: Target<'_>,
        draw: Draw<'_, Background<'_>>,
        scratch: &mut Vec<u64>,
    ) {
        // Never load a driver on the window thread, for a small repaint, or
        // just because a theme supports glass. The current frame stays CPU.
        if let Self::Lazy { auto } = *self
            && d3d::interior(&draw).is_some()
        {
            let (tx, rx) = mpsc::channel();
            *self = if std::thread::Builder::new()
                .name("glass-d3d11".into())
                .spawn(move || {
                    let _ = tx.send(d3d::Glass::open(auto));
                })
                .is_ok()
            {
                Self::Starting(rx)
            } else {
                Self::Cpu
            };
        }
        if let Self::Starting(rx) = self {
            match rx.try_recv() {
                Ok(Ok(gpu)) => *self = Self::Backend(Box::new(gpu)),
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => *self = Self::Cpu,
                Err(TryRecvError::Empty) => {}
            }
        }
        match self {
            Self::Cpu | Self::Lazy { .. } | Self::Starting(_) => {
                target.cpu(scratch).draw_surface(draw)
            }
            Self::Backend(backend) => {
                if backend.draw(target, draw).is_err() {
                    *self = Self::Failed;
                }
            }
            // Do not mix CPU and partially written backend pixels.
            // Canvas replays the whole frame from its immutable backdrop.
            Self::Failed => {}
        }
    }
}
