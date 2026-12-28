//! What the services part needs from the phone app above it.
//!
//! Used by `apple::services::photos_ui`. Opened by `crate::open_doors`.
//!
//! Main parts, in order: Android's photo picker.

gamebridge_base::doors! {
    /// Opens the phone's photo picker; the answer comes later under `token`.
    #[cfg(target_os = "android")]
    fn pick_media(token: u64, kinds: &str, limit: i32) -> bool;
}
