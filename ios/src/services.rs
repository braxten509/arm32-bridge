//! The services part of the iPhone layer: the app's own life, Game Center, purchases, networking, maps and Apple's smaller kits.
//!
//! Built on the screens part (`ios/src/screens.rs`), whose modules are named here again, and calls upwards only
//! through `doors::services`. Built by `ios/parts/services/`.
//!
//! Main parts, in order: the lower parts' modules, `doors`, and this part's of Apple's libraries.

// Stand-ins are registered by address, so functions are turned into numbers on purpose.
#![allow(unknown_lints, function_casts_as_integer)]

#[cfg(feature = "own_tests")]
#[macro_use]
extern crate gamebridge_own_test;

pub use gamebridge_screens::{apple_objects, apple_system, loader, log, own_tests};

pub mod doors {
    pub use gamebridge_screens::doors::*;

    pub mod services;
}

pub mod apple {
    pub use gamebridge_screens::apple::*;

    pub mod services;
}
