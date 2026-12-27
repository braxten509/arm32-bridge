//! `SFAuthenticationSession`: a web sign-in that ends as if the player cancelled it.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::string`, `services::extras`,
//! `screens::controls`, `shared::{object, properties}`, `loader`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register` and the methods.
//!
//! No web page can be shown to sign in on, so starting a session answers with
//! `SFAuthenticationErrorCanceledLogin`, later and on the main queue.

use crate::apple::core_data::string;
use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::services::extras;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::mach::{block_copy, block_release};
use crate::loader::symbols::{leak, Registry};

const ERROR_DOMAIN: &str = "com.apple.SafariServices.Authentication";
/// `SFAuthenticationErrorCanceledLogin`.
const CANCELED_LOGIN: isize = 1;

/// Registers `SFAuthenticationSession` and its error domain.
pub(super) fn register(registry: &mut Registry) {
    registry.data(
        "SFAuthenticationErrorDomain",
        leak(string::make(ERROR_DOMAIN)) as *const Id as usize,
    );
    let class = define_class("SFAuthenticationSession", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithURL:callbackURLScheme:completionHandler:", init as usize),
            ("start", start as usize),
            ("cancel", cancel as usize),
        ],
    );
}

/// Keeps a copy of the handler, letting go of the one before.
fn keep(this: Id, handler: usize) {
    let kept = match handler {
        0 => 0,
        handler => block_copy(handler as *mut _) as u64,
    };
    let previous = property_get(this, "handler").unwrap_or(0);
    property_set(this, "handler", kept);
    if previous != 0 {
        block_release(previous as usize as *mut _);
    }
}

extern "C" fn init(this: Id, _: Sel, _url: Id, _scheme: Id, handler: usize) -> Id {
    keep(this, handler);
    this
}

/// Says yes, and reports the cancellation later: `void (^)(NSURL *, NSError *)`.
extern "C" fn start(this: Id, _: Sel) -> bool {
    let handler = property_get(this, "handler").unwrap_or(0) as usize;
    if handler == 0 {
        return false;
    }
    let error = extras::error(ERROR_DOMAIN, CANCELED_LOGIN, "The sign-in was cancelled");
    call_block_later_releasing(handler, [0, error, 0], vec![error]);
    keep(this, 0);
    true
}

/// A cancelled session never calls its handler.
extern "C" fn cancel(this: Id, _: Sel) {
    keep(this, 0);
}
