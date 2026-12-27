//! Whether the device's owner can be asked to prove it is them: passcode, Touch ID or Face ID.
//!
//! Used by `crate::apple::services::unavailable::authentication` (`LAContext`) and by the key code in
//! `crate::apple::core_data`. Uses nothing else.
//!
//! No passcode or biometry is set up for iPhone games here, so nobody can be checked. Whatever needs
//! that check has to fail: it is never done without the check.

/// Why the owner was not checked: there is no way to.
pub(crate) struct CannotCheck;

/// Checks that the owner is the one asking. A real check would go here; only its success lets a caller go on.
pub(crate) fn check_owner() -> Result<(), CannotCheck> {
    Err(CannotCheck)
}
