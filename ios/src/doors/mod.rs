//! Doors: how a lower part of the iPhone layer calls a higher one it can't name.
//!
//! The layer is built in parts, each on top of the ones below it (`ios/parts/`). A lower part lists the few
//! functions it needs from above in a file here; `crate::open_doors` puts the real ones in at the start.
//! So a change in a higher part never builds the lower ones again.
//!
//! Used by every part. Main parts, in order: the lists, one file for each part that has any, and `doors!`.

/// Makes the doors of one part: a struct of functions, `open` to put them in, and a function for each to call.
#[macro_export]
macro_rules! doors {
    ($($(#[$mark:meta])* fn $name:ident($($argument:ident: $kind:ty),* $(,)?) $(-> $answer:ty)?;)*) => {
        /// The real function behind each door.
        pub struct Doors {
            $($(#[$mark])* pub $name: fn($($kind),*) $(-> $answer)?,)*
        }

        static OPENED: std::sync::OnceLock<Doors> = std::sync::OnceLock::new();

        /// Puts the real functions in; the first ones stay.
        pub fn open(doors: Doors) {
            let _ = OPENED.set(doors);
        }

        /// Whether the doors are open yet. Only what runs before the start needs to ask.
        pub fn are_open() -> bool {
            OPENED.get().is_some()
        }

        $($(#[$mark])* pub fn $name($($argument: $kind),*) $(-> $answer)? {
            let doors = OPENED.get().expect("the doors are opened first thing at the start");
            (doors.$name)($($argument),*)
        })*
    };
}

pub mod base;
