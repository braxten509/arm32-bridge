//! 32-bit callable addresses for saved framework method implementations.
//!
//! Reflection binds code and argument conversions when it hands out an IMP.
//! Calling that IMP still passes the receiver and selector supplied by the caller.

use std::sync::{Arc, Mutex};

use crate::apple_objects::runtime;

use super::super::classes::Lookup;
use super::super::convert::HostCallOptions;
use super::super::encoding::Signature;
use super::guest_send::call_host_message;
use super::lookup::{framework_row, host_signature};
use super::{lock, u32_at, Bridge, GuestSide};

const PREFIX: &str = "__gamebridge_bound_method_";

pub(super) struct BoundMethod {
    address: u32,
    class: String,
    name: String,
    implementation: usize,
    signature: Arc<Signature>,
    options: HostCallOptions,
}

impl Bridge {
    /// The defining guest class, callable IMP and type encoding of a reflected method.
    pub(crate) fn reflected_method(
        &mut self,
        guest: &dyn GuestSide,
        class: u32,
        name: &str,
    ) -> Option<(u32, u32, String)> {
        let (framework, meta) = if self.classes.class(class).is_some() {
            match self.classes.lookup_with_owner(class, name) {
                (owner, Lookup::Guest(method)) => return Some((owner, method.imp, method.types.clone())),
                (_, Lookup::Framework { class, meta }) => (class, meta),
                (_, Lookup::Missing) => return None,
            }
        } else {
            self.framework_by_guest.get(&class)?.clone()
        };
        self.framework_method(guest, &framework, meta, name)
    }

    fn framework_method(
        &mut self,
        guest: &dyn GuestSide,
        framework: &str,
        meta: bool,
        name: &str,
    ) -> Option<(u32, u32, String)> {
        let host_class = runtime::existing_class(framework, meta)?;
        let selector = runtime::sel(name);
        let (owner, implementation, owner_name, owner_meta) = {
            let state = runtime::lock();
            let owner = state.owner_of(host_class, selector)?;
            let record = state.classes.get(&owner)?;
            (owner, *record.methods.get(&selector)?, record.name.clone(), record.meta)
        };
        let (instance, metaclass) = self.framework_class(guest, &owner_name);
        let declaring = if owner_meta { metaclass } else { instance };
        if implementation == super::super::mirror::trampoline_address() {
            let method = self.classes.framework_category_method(&owner_name, owner_meta, name)?;
            return Some((declaring, method.imp, method.types.clone()));
        }
        let types = framework_row(&owner_name, name)
            .filter(|row| !row.unsupported)
            .or_else(|| framework_row(framework, name).filter(|row| !row.unsupported))
            .map(|row| row.encoding.to_string())
            .or_else(|| self.classes.types_for_selector(name).map(str::to_owned))
            .or_else(|| crate::apple::shared::described::encoding(owner, selector).map(|(types, _)| types))?;
        let key = (owner, selector, implementation);
        if let Some(&index) = self.bound_addresses.get(&key) {
            return Some((declaring, self.bound_methods[index].address, types));
        }
        let (signature, options) = host_signature(self, 0, (&owner_name, owner_meta), name)
            .or_else(|_| host_signature(self, 0, (framework, meta), name))
            .ok()?;
        let index = self.bound_methods.len();
        let address = guest.bound_method_address(&format!("{PREFIX}{}_{index}", self.id));
        self.bound_methods.push(BoundMethod {
            address,
            class: owner_name,
            name: name.to_owned(),
            implementation,
            signature: Arc::new(signature),
            options,
        });
        self.bound_addresses.insert(key, index);
        Some((declaring, address, types))
    }
}

/// Executes a saved IMP by address, regardless of subsequent method-table changes.
pub(in crate::iphone_32bit::objects) fn call_bound_method(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    name: &str,
    words: &dyn Fn(u32) -> u32,
) -> Option<Result<u64, String>> {
    let (game, index) = name.strip_prefix(PREFIX)?.split_once('_')?;
    let (game, index): (usize, usize) = (game.parse().ok()?, index.parse().ok()?);
    let state = lock(bridge);
    let method = state.bound_methods.get(index).filter(|_| state.id == game)?;
    let class = method.class.clone();
    let name = method.name.clone();
    let implementation = method.implementation;
    let signature = Arc::clone(&method.signature);
    let options = method.options;
    let receiver = words(u32::from(signature.ret.guest_returns_in_memory()));
    let game_dealloc = name == "dealloc"
        && state
            .classes
            .class(u32_at(guest, receiver))
            .is_some_and(|record| !record.meta);
    drop(state);
    let result = (|| {
        if game_dealloc {
            super::lifecycle::destruct(bridge, guest, receiver)?;
            super::super::functions::object_dying(&super::super::functions::Ctx { bridge, g: guest }, receiver)?;
        }
        let result = call_host_message(
            bridge,
            lock(bridge),
            guest,
            receiver,
            &class,
            &name,
            implementation,
            &signature,
            options,
            words,
            game_dealloc,
        )?;
        Ok(u64::from(result.r0) | u64::from(result.r1) << 32)
    })();
    Some(result)
}
