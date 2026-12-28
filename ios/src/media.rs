//! The media part of the iPhone layer: films, photos, web access and JavaScript.
//!
//! Built on the audio part (`ios/src/audio.rs`), whose modules are named here again, and calls upwards only
//! through `doors::media`. Built by `ios/parts/media/`.
//!
//! Main parts, in order: the lower parts' modules, `doors`, and this part's of Apple's libraries.

// Stand-ins are registered by address, so functions are turned into numbers on purpose.
#![allow(unknown_lints, function_casts_as_integer)]

#[cfg(feature = "own_tests")]
#[macro_use]
extern crate gamebridge_own_test;

pub use gamebridge_audio::{apple_objects, apple_system, loader, log, own_tests};

pub mod doors {
    pub use gamebridge_audio::doors::*;

    pub mod media;
}

pub mod apple {
    pub use gamebridge_audio::apple::*;

    pub mod media;
}
