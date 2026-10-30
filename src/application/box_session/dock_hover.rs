//! Ephemeral presentation values, never configuration or native input state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DockHover {
    pub focus: f64,
    pub strength: f64,
}
