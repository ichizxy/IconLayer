//! A canvas owns one compositor. It receives only physical draw commands
//! and resolved textures, never a design ID, source handle or permission.
use ui_core::material::{Backend, Background, Draw, Renderer, Target};

#[derive(Default)]
pub(super) enum SurfaceDriver {
    #[default]
    Cpu,
    Backend(Box<dyn Backend>),
    Failed,
}

impl SurfaceDriver {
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
        match self {
            Self::Cpu => target.cpu(scratch).draw_surface(draw),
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
