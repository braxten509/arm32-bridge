//! The screens part of the iPhone layer: views, controls, tables, storyboards, touches and typing.
//!
//! Built on the media part (`ios/src/media.rs`), whose modules are named here again, and calls upwards only
//! through `doors::screens`. Built by `ios/parts/screens/`.
//!
//! Main parts, in order: the lower parts' modules, `doors`, and this part's of Apple's libraries.

// Stand-ins are registered by address, so functions are turned into numbers on purpose.
#![allow(unknown_lints, function_casts_as_integer)]

#[cfg(feature = "own_tests")]
#[macro_use]
extern crate gamebridge_own_test;

pub use gamebridge_media::{apple_objects, apple_system, loader, log, own_tests};

pub mod doors {
    pub use gamebridge_media::doors::*;

    pub mod screens;
}

pub mod apple {
    pub use gamebridge_media::apple::*;

    pub mod screens;
}
