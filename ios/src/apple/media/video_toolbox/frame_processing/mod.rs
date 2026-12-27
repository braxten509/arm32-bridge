//! Video Toolbox frame processor: frame-rate conversion, optical flow, motion blur, and scaling.
//!
//! Used by `super::register`. Uses `super::{motion, pictures}` and `crate::apple::services::extras`.
//!
//! Main parts, in order: `configurations`, `parameters`, `processor`, `effects`, and `register`.

mod configurations;
mod effects;
mod parameters;
mod processor;

/// Makes the frame processor's classes.
pub(super) fn register() {
    parameters::register();
    configurations::register();
    processor::register();
}
