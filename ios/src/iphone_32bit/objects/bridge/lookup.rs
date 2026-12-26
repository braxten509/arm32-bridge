//! Objective-C method resolution, framework category lookup, and selector signature helpers.
//!
//! Used by `bridge` (`guest_send`, `host_dispatch`, `lifecycle`, `specials`), `forward`, and
//! `functions` to decide whether a selector lands in game code, a framework category, or the
//! host runtime, and to find armv7 type encodings. Uses `crate::apple_objects::runtime` and
//! sibling `classes`, `convert`, `encoding`, `mirror`, and `selectors` modules.
//!
//! Main parts, in order: `Target`, public `message_stub` and `framework_row`, internal
//! `is_exception_class` and `host_signature`, and `Bridge` resolution/query methods.

use crate::apple::core_data::saved_objects;
use crate::apple::shared::described;
use crate::apple_objects::runtime;

use super::super::classes::Lookup;
use super::super::convert::HostCallOptions;
use super::super::encoding::Signature;
use super::super::mirror;
use super::super::selectors::{FrameworkSelector, FrameworkSelectors};
use super::{Bridge, GuestSide, MISSING_METHOD};

/// Where a message goes.
pub(super) enum Target {
    Guest {
        imp: u32,
        types: String,
    },
    Host {
        class: String,
        meta: bool,
        via_super: bool,
    },
    /// No method in the game's class chain (the error if not forwarded).
    Missing(String),
}

/// The function a framework method's guest IMP is: `objc_msgSend`'s stand-in,
/// or `objc_msgSend_stret`'s when its result (by `types`, the method's
/// encoding) comes back through a hidden first pointer.
pub fn message_stub(guest: &dyn GuestSide, types: Option<&str>) -> u32 {
    let in_memory = types
        .and_then(|encoding| Signature::parse_method(encoding).ok())
        .is_some_and(|signature| signature.ret.guest_returns_in_memory());
    guest.function_address(if in_memory {
        "objc_msgSend_stret"
    } else {
        "objc_msgSend"
    })
}

/// The framework table's row for a message to an instance of the host class
/// `class`: that class's own row (`class:Name`), else the general one.
pub fn framework_row(class: &str, selector: &str) -> Option<&'static FrameworkSelector> {
    let is_kind = |name: &str| {
        let (receiver, named) = (runtime::class_named(class), runtime::class_named(name));
        let runtime_state = runtime::lock();
        receiver != 0 && named != 0 && runtime_state.is_subclass(receiver, named)
    };
    FrameworkSelectors::builtin().get_for(selector, is_kind)
}

/// Whether framework class `name` is `NSException` or a subclass.
pub(super) fn is_exception_class(name: &str) -> bool {
    let Some(class) = runtime::existing_class(name, false) else {
        return false;
    };
    let exception = runtime::class_named("NSException");
    runtime::lock().is_subclass(class, exception)
}

/// Type encoding for a message the host answers: the framework table, else
/// the game's own method of the same name (an override has the same types).
pub(super) fn host_signature(
    bridge: &Bridge,
    receiver: runtime::Id,
    (class, meta): (&str, bool),
    selector: &str,
) -> Result<(Signature, HostCallOptions), String> {
    // A field of a saved object may have the name of any method, and belongs to the game's own class.
    let own_class = runtime::lock().class_of(receiver);
    if let Some((types, real_float)) = saved_objects::encoding(own_class, runtime::sel(selector)) {
        return Ok((Signature::parse_method(&types)?, options_for(real_float)));
    }
    if let Some(entry) = framework_row(class, selector) {
        if entry.unsupported {
            return Err(format!(
                "{MISSING_METHOD}{}[{class} {selector}]: it passes four numbers in one register, which no 32-bit game can",
                if meta { "+" } else { "-" }
            ));
        }
        let options = HostCallOptions {
            real_float: entry.real_float,
            real_float_result: entry.real_float_result,
            varargs: entry.varargs,
            arrays: entry.arrays,
            host_bytes: entry.host_bytes,
            not_found: entry.not_found,
            format_arg: entry.format_arg,
        };
        return Ok((entry.signature.clone(), options));
    }
    if let Some(types) = bridge.classes.types_for_selector(selector) {
        return Ok((Signature::parse_method(types)?, HostCallOptions::default()));
    }
    if let Some((types, real_float)) = described_types(class, meta, selector) {
        return Ok((Signature::parse_method(&types)?, options_for(real_float)));
    }
    Err(format!(
        "{MISSING_METHOD}{}[{class} {selector}]: no type encoding for this framework selector (add it to framework_selectors.tsv)",
        if meta { "+" } else { "-" }
    ))
}

fn options_for(real_float: bool) -> HostCallOptions {
    HostCallOptions {
        real_float,
        real_float_result: real_float,
        ..HostCallOptions::default()
    }
}

/// The types of a method that one of `apple::shared::described`'s tables made.
fn described_types(class: &str, meta: bool, selector: &str) -> Option<(String, bool)> {
    let class = runtime::existing_class(class, meta)?;
    let selector = runtime::sel(selector);
    described::encoding(class, selector)
}

impl Bridge {
    /// Whether a receiver whose isa is `isa` answers `selector`: a game method, a
    /// game category on a framework class, or the host class's own method.
    pub(crate) fn answers(&self, isa: u32, selector: &str) -> bool {
        let host_selector = runtime::sel(selector);
        let framework = |class: &str, meta: bool| {
            self.framework_category(class, meta, selector).is_some()
                || (runtime::existing_class(class, meta)
                    .is_some_and(|host| runtime::lock().lookup(host, host_selector).is_some())
                    && self.can_be_called(class, meta, selector))
        };
        if self.classes.class(isa).is_some() {
            let answers = match self.classes.lookup(isa, selector) {
                Lookup::Guest(_) => true,
                Lookup::Framework { class, meta } => framework(&class, meta),
                Lookup::Missing => false,
            };
            return answers || self.saved_field_types(isa, selector).is_some();
        }
        self.framework_by_guest
            .get(&isa)
            .is_some_and(|(class, meta)| framework(class, *meta))
    }

    /// The types of a method that a game declares for a saved object's field but doesn't write (`@dynamic`).
    fn saved_field_types(&self, isa: u32, selector: &str) -> Option<String> {
        let class = self.classes.class(isa).filter(|class| !class.meta)?;
        let host = runtime::existing_class(&class.name, false)?;
        saved_objects::encoding(host, runtime::sel(selector)).map(|(types, _)| types)
    }

    /// Whether objects whose isa is `isa` have `selector` from a host class, but a 32-bit game can't call it.
    pub(super) fn is_out_of_reach(&self, isa: u32, selector: &str) -> bool {
        let host_selector = runtime::sel(selector);
        let is_closed = |class: &str, meta: bool| {
            self.framework_category(class, meta, selector).is_none()
                && runtime::existing_class(class, meta)
                    .is_some_and(|host| runtime::lock().lookup(host, host_selector).is_some())
                && !self.can_be_called(class, meta, selector)
        };
        if self.classes.class(isa).is_some() {
            return match self.classes.lookup(isa, selector) {
                Lookup::Framework { class, meta } => is_closed(&class, meta),
                _ => false,
            };
        }
        self.framework_by_guest
            .get(&isa)
            .is_some_and(|(class, meta)| is_closed(class, *meta))
    }

    /// Whether the values of a host method are known, so that a 32-bit game can call it. A game that is told
    /// "no" takes its way for older iPhones.
    fn can_be_called(&self, class: &str, meta: bool, selector: &str) -> bool {
        let known = match framework_row(class, selector) {
            Some(row) => !row.unsupported,
            None => {
                self.classes.types_for_selector(selector).is_some() || described_types(class, meta, selector).is_some()
            }
        };
        if !known {
            crate::log!("{class} answers {selector}, but how a 32-bit game passes its values isn't known");
        }
        known
    }

    /// Whether the game itself answers `selector` for a receiver whose isa is
    /// `isa` (its own method or a category method, not the host's).
    pub(crate) fn game_answers(&self, isa: u32, selector: &str) -> bool {
        if self.classes.class(isa).is_some() {
            return match self.classes.lookup(isa, selector) {
                Lookup::Guest(_) => true,
                Lookup::Framework { class, meta } => self.framework_category(&class, meta, selector).is_some(),
                Lookup::Missing => false,
            };
        }
        self.framework_by_guest
            .get(&isa)
            .is_some_and(|(class, meta)| self.framework_category(class, *meta, selector).is_some())
    }

    /// The armv7 type encoding of the method a receiver whose isa is `isa`
    /// answers `selector` with (the game's own, else the framework table's for a
    /// method the host has); `None` when it has no such method.
    pub(crate) fn armv7_method_types(&self, isa: u32, selector: &str) -> Option<String> {
        let framework = |class: &str, meta: bool| -> Option<String> {
            if let Some((_, types)) = self.framework_category(class, meta, selector) {
                return Some(types);
            }
            let (host, host_selector) = (runtime::existing_class(class, meta)?, runtime::sel(selector));
            runtime::lock().lookup(host, host_selector)?;
            match framework_row(class, selector) {
                Some(row) => (!row.unsupported).then(|| row.encoding.to_string()),
                None => described_types(class, meta, selector).map(|(types, _)| types),
            }
        };
        if self.classes.class(isa).is_some() {
            if let Some(types) = self.saved_field_types(isa, selector) {
                return Some(types);
            }
            return match self.classes.lookup(isa, selector) {
                Lookup::Guest(method) => Some(method.types.clone()),
                Lookup::Framework { class, meta } => framework(&class, meta),
                Lookup::Missing => None,
            };
        }
        let (class, meta) = self.framework_by_guest.get(&isa)?;
        framework(class, *meta)
    }

    /// Where a message to an object whose isa is `isa` goes.
    pub(super) fn resolve(&self, isa: u32, selector: &str) -> Result<Target, String> {
        if self.classes.class(isa).is_some() {
            return match self.classes.lookup(isa, selector) {
                Lookup::Guest(method) => Ok(Target::Guest {
                    imp: method.imp,
                    types: method.types.clone(),
                }),
                Lookup::Framework { class, meta } => self.framework_target(&class, meta, selector, false),
                Lookup::Missing => Ok(Target::Missing(format!(
                    "{MISSING_METHOD}{}{selector}]: no method in the game's class chain",
                    self.describe(isa)
                ))),
            };
        }
        match self.framework_by_guest.get(&isa) {
            Some((class, meta)) => self.framework_target(class, *meta, selector, false),
            None => Err(format!("message {selector} to an object with unknown isa {isa:#x}")),
        }
    }

    /// A super call's target, searched from game class `parent` up: a
    /// framework class at the end answers with its own host method (the
    /// receiver's host class would find the game's override again).
    pub(super) fn resolve_super(&self, parent: u32, selector: &str) -> Result<Target, String> {
        match self.classes.lookup(parent, selector) {
            Lookup::Guest(method) => Ok(Target::Guest {
                imp: method.imp,
                types: method.types.clone(),
            }),
            Lookup::Framework { class, meta } => self.framework_target(&class, meta, selector, true),
            Lookup::Missing => Ok(Target::Missing(format!(
                "{MISSING_METHOD}{}{selector}]: super call finds no method",
                self.describe(parent)
            ))),
        }
    }

    /// A framework class answers, unless the game added a category method
    /// to it or to one of its host superclasses.
    pub(super) fn framework_target(
        &self,
        class: &str,
        meta: bool,
        selector: &str,
        via_super: bool,
    ) -> Result<Target, String> {
        if let Some((implementation, types)) = self.framework_category(class, meta, selector) {
            return Ok(Target::Guest {
                imp: implementation,
                types,
            });
        }
        Ok(Target::Host {
            class: class.to_string(),
            meta,
            via_super,
        })
    }

    /// The game's category method `selector` on framework class `class` or a host
    /// superclass, unless a class nearer the receiver has its own (native)
    /// method: categories and native methods are searched together, the
    /// nearest wins, like the host's own lookup. `(imp, types)`
    pub(super) fn framework_category(&self, class: &str, meta: bool, selector: &str) -> Option<(u32, String)> {
        let host_selector = runtime::sel(selector);
        let trampoline = mirror::trampoline_address();
        let mut host = runtime::existing_class(class, meta)?;
        loop {
            let (name, is_meta, native, superclass) = {
                let runtime_state = runtime::lock();
                let record = runtime_state.classes.get(&host)?;
                (
                    record.name.clone(),
                    record.meta,
                    record.methods.get(&host_selector).copied(),
                    record.superclass,
                )
            };
            if let Some(method) = self.classes.framework_category_method(&name, is_meta, selector) {
                return Some((method.imp, method.types.clone()));
            }
            // A category's own trampoline is not a native method.
            if native.is_some_and(|implementation| implementation != trampoline) {
                return None;
            }
            if superclass == 0 {
                return None;
            }
            host = superclass;
        }
    }
}
