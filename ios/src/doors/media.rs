//! What the media part (films, photos, the web) needs from the parts above it.
//!
//! Used by `apple::media::web`. Opened by `crate::open_doors`.
//!
//! Main parts, in order: the phone's own web access.

#[cfg(target_os = "android")]
use crate::apple::media::web::session_transfer::{Failure, Limits};

gamebridge_base::doors! {
    /// Asks the phone app to fetch something from the web.
    #[cfg(target_os = "android")]
    fn perform_live_http(
        request: &gamebridge_offline::Request,
        limits: Limits,
        destination: Option<&std::path::Path>,
        task: usize,
    ) -> Result<gamebridge_offline::Response, Failure>;
}
