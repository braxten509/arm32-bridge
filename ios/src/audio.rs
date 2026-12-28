//! The audio part of the iPhone layer: sound games play, record and mix, and MIDI.
//!
//! Built on the graphics part (`ios/src/graphics.rs`), whose modules are named here again, and calls upwards only
//! through `doors::audio`. Built by `ios/parts/audio/`.
//!
//! Main parts, in order: the lower parts' modules, `doors`, and this part's of Apple's libraries.

// Stand-ins are registered by address, so functions are turned into numbers on purpose.
#![allow(unknown_lints, function_casts_as_integer)]

#[cfg(feature = "own_tests")]
#[macro_use]
extern crate gamebridge_own_test;

pub use gamebridge_graphics::{apple_objects, apple_system, loader, log, own_tests};

pub mod doors {
    pub use gamebridge_graphics::doors::*;

    pub mod audio;
}

pub mod apple {
    pub use gamebridge_graphics::apple::*;

    pub mod audio;
}
