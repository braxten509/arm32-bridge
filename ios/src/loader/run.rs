//! Puts every stand-in on the list games' programs are linked against.
//!
//! Used by `super::start` and by every test that needs Apple's classes. Uses `crate::doors`: the parts that
//! register themselves lie above this one.
//!
//! Main parts, in order: `setup`.

/// Registers everything Apple's libraries offer, once.
pub fn setup() {
    static READY: std::sync::Once = std::sync::Once::new();
    READY.call_once(|| {
        super::symbols::with(crate::doors::base::register_everything);
        crate::log!(
            "{} stand-in symbols ready",
            super::symbols::with(|registry| registry.len())
        );
    });
}
