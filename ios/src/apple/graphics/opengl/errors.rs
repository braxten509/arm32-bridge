//! Error checks for bridge operations that need to know whether a GL command succeeded.

use super::library::{glGetError, Enum};
use crate::apple::graphics::eagl;

/// Returns older game errors before any subsequently reported driver error.
pub(super) extern "C" fn game_error() -> Enum {
    eagl::next_error().unwrap_or_else(|| unsafe { glGetError() })
}

/// Records a bridge-generated error after any errors already waiting in the driver.
pub(super) fn report_error(error: Enum) {
    preserve_driver_errors();
    eagl::save_error(error);
}

fn preserve_driver_errors() {
    loop {
        let error = unsafe { glGetError() };
        if error == 0 {
            return;
        }
        eagl::save_error(error);
    }
}

/// Runs an operation that needs a success result, saving any pre-existing game errors.
pub(crate) fn check_operation(operation: impl FnOnce()) -> bool {
    preserve_driver_errors();
    operation();
    let mut succeeded = true;
    loop {
        let error = unsafe { glGetError() };
        if error == 0 {
            return succeeded;
        }
        succeeded = false;
        eagl::save_error(error);
    }
}
