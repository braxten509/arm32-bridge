//! `NSError`'s text providers: blocks that make an error's words when somebody asks for them.
//!
//! Used by `super::errors`, whose texts fall back to a provider when the error itself says
//! nothing. Swift registers one for each of its own error types that describe themselves.
//!
//! Uses `crate::apple::core_data::string` and `crate::apple_system::mach` for the blocks.
//!
//! Main parts, in order: the providers by domain, `provided`, the two Objective-C methods.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::string;
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::apple_system::mach::{block_copy, BlockHeader};

/// The block for each domain, by the domain's text; a replaced one is kept, as it may be running.
static PROVIDERS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

/// Adds the methods to `NSError`.
pub(super) fn register(error_class: Class) {
    class_methods(
        error_class,
        &[
            ("setUserInfoValueProviderForDomain:provider:", set_provider as usize),
            ("userInfoValueProviderForDomain:", provider as usize),
        ],
    );
}

/// What the domain's provider answers for `key`, or nil.
pub(super) fn provided(error: Id, domain: &str, key: &str) -> Id {
    let block = block_for(domain);
    if block == 0 {
        return 0;
    }
    let invoke: extern "C" fn(usize, Id, Id) -> Id =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    invoke(block, error, string::make(key))
}

fn block_for(domain: &str) -> usize {
    let providers = PROVIDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    providers
        .as_ref()
        .and_then(|table| table.get(domain).copied())
        .unwrap_or(0)
}

extern "C" fn set_provider(_: Class, _: Sel, domain: Id, block: usize) {
    let domain = string::get(domain);
    let copied = match block {
        0 => 0,
        block => block_copy(block as *mut BlockHeader) as usize,
    };
    let mut providers = PROVIDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = providers.get_or_insert_with(HashMap::new);
    if copied == 0 {
        table.remove(&domain);
    } else {
        table.insert(domain, copied);
    }
}

extern "C" fn provider(_: Class, _: Sel, domain: Id) -> usize {
    block_for(&string::get(domain))
}
