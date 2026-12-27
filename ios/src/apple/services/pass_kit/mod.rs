//! PassKit: Apple Pay requests and buttons, Wallet passes, and identity requests.
//!
//! Used by `super::register`. Uses `crate::apple::shared`, `screens::controls`, `services::extras`
//! and `services::branded_buttons`. There is no Wallet and no way to pay here: every check answers no,
//! and the values a game builds work and can be read back.
//!
//! Main parts, in order: `register`.

mod buttons;
mod identity;
mod payments;
mod wallet;

/// Registers every class and function of the framework.
pub(crate) fn register() {
    payments::register();
    wallet::register();
    buttons::register();
    identity::register();
}
