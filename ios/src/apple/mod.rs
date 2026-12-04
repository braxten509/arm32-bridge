//! Apple framework layers reorganized by feature.
//!
//! Used by the iOS library root and gradually absorbing modules from `fw/` into
//! plain feature folders (`shared`, `core_data`, `screens`, `graphics`, `audio`,
//! `media`, `services`). Main part: shared helpers and hooks in `shared`.

pub mod shared;
