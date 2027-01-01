//! Objective-C runtime C functions and 32-bit Apple Blocks runtime for 32-bit games.
//!
//! Used by `objects::wire` (which registers these functions as translator imports),
//! `objects::{bridge, dispatch, exceptions, forward}`, and `iphone_32bit::game_fixes`.
//! Uses `objects::{bridge, classes, convert, dispatch, encoding, exceptions, mirror, selectors}`,
//! `apple_objects::runtime`, and `loader::{symbols, trap}`.
//!
//! Each function reads armv7 argument words (`r0`-`r3` then stack) through [`Words`] and returns
//! `r0 | r1 << 32`. Ownership, reflection, and block internals live in focused job submodules.
//!
//! Main parts, in order: job submodules and re-exports, `Ctx` and `ObjcFn` types,
//! `HOST_FUNCTIONS` table, `functions()` dispatch table, `call_function`, message-send helpers,
//! and `NSGetSizeAndAlignment`.

mod blocks;
mod ownership;
mod reflection;
mod reflection_extras;
mod reflection_protocols;

#[cfg(feature = "own_tests")]
mod blocks_tests;
#[cfg(feature = "own_tests")]
mod ownership_tests;
#[cfg(feature = "own_tests")]
mod reflection_tests;

use super::bridge::{
    call_host_function, construct_pending, send_from_guest, Bridge, GuestSide, SendKind, MISSING_METHOD,
};
use super::convert::{GuestRet, HostCallOptions};
use super::dispatch;
use super::encoding::{parse_one, Signature};
use super::exceptions;
use super::selectors::Varargs;
use crate::apple_objects::runtime;
use crate::loader::symbols;
use crate::loader::trap::KEEP_GOING;
use rustc_hash::FxHashMap;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard, OnceLock};

pub use blocks::{
    block_copy, block_release, block_to_host, block_to_host_with_signature, count_release, count_retain, load_flags,
    release_guest_block,
};
pub(super) use ownership::{describe_exception, object_dying};
pub(super) use reflection::{class_name, superclass};

/// Foundation C functions that take or return objects and are answered by the host layer.
///
/// Each entry holds `(c_name, armv7_type_encoding, varargs_kind)` where the encoding lists the
/// return type followed by argument types without `self`/`_cmd`.
pub const HOST_FUNCTIONS: &[(&str, &str, Varargs)] = &[
    ("NSLog", "v@", Varargs::Format),
    ("NSLogv", "v@*", Varargs::VaList),
    // class_respondsToSelector(Class, SEL): BOOL
    ("class_respondsToSelector", "c#::", Varargs::None),
    // CFString*Format* functions (format string + variadic args or va_list)
    ("CFStringCreateWithFormat", "@@@@", Varargs::Format),
    ("CFStringCreateWithFormatAndArguments", "@@@@*", Varargs::VaList),
    ("CFStringAppendFormat", "v@@@", Varargs::Format),
    ("CFStringAppendFormatAndArguments", "v@@@*", Varargs::VaList),
    // Keychain queries return CFTypeRef values through an `id *` out-parameter.
    ("SecItemAdd", "i@^@", Varargs::None),
    ("SecItemCopyMatching", "i@^@", Varargs::None),
    ("SecItemUpdate", "i@@", Varargs::None),
    ("SecItemDelete", "i@", Varargs::None),
];

/// Size in bytes of the dummy `NSDefaultMallocZone` allocation.
const DEFAULT_ZONE_BYTES: u32 = 16;

/// Shared call context passed to every Objective-C runtime C function implementation.
pub struct Ctx<'a> {
    pub bridge: &'a Mutex<Bridge>,
    pub g: &'a dyn GuestSide,
}

type Words<'a> = &'a dyn Fn(u32) -> u32;

/// Signature of a 32-bit Objective-C runtime C function stand-in.
pub type ObjcFn = fn(&Ctx, Words) -> Result<u64, String>;

impl Ctx<'_> {
    /// Sends `name` to a guest object from inside the bridge itself.
    pub fn send(&self, receiver: u32, name: &str, arguments: &[u32]) -> Result<u32, String> {
        if receiver == 0 {
            return Ok(0);
        }
        let selector = self.name(name);
        let words: Vec<u32> = [receiver, selector].iter().chain(arguments).copied().collect();
        let get = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        Ok(send_from_guest(self.bridge, self.g, SendKind::Normal, &get)?.r0)
    }

    pub(super) fn word(&self, address: u32) -> u32 {
        self.g.read_u32(address)
    }

    pub(super) fn set_word(&self, address: u32, value: u32) {
        self.g.write(address, &value.to_le_bytes())
    }

    pub(super) fn cstr(&self, address: u32) -> String {
        if address == 0 {
            return String::new();
        }
        unsafe { runtime::cstr(self.g.host_address(address)) }
    }

    /// Returns one permanent guest C string per text (shared with selector names).
    pub(super) fn name(&self, text: &str) -> u32 {
        self.lock().guest_selector(self.g, text)
    }

    /// Tells this game's records from another's: two games' memory (as in
    /// checks running side by side) can use the same guest addresses.
    pub(super) fn game(&self) -> usize {
        std::ptr::from_ref(self.bridge) as usize
    }

    fn lock(&self) -> MutexGuard<'_, Bridge> {
        self.bridge.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn retain(&self, object: u32) -> Result<u32, String> {
        self.send(object, "retain", &[])?;
        Ok(object)
    }

    fn release(&self, object: u32) -> Result<(), String> {
        self.send(object, "release", &[]).map(|_| ())
    }

    fn autorelease(&self, object: u32) -> Result<u32, String> {
        self.send(object, "autorelease", &[])?;
        Ok(object)
    }
}

/// Returns every Objective-C, dispatch, and blocks C function provided here, keyed by C name.
pub fn functions() -> &'static [(&'static str, ObjcFn)] {
    &[
        ("objc_msgSend", |context, words| send(context, words, SendKind::Normal)),
        ("objc_msgSend_stret", |context, words| {
            send(context, words, SendKind::Stret)
        }),
        ("objc_msgSendSuper2", |context, words| {
            send(context, words, SendKind::Super2)
        }),
        ("objc_msgSendSuper2_stret", |context, words| {
            send(context, words, SendKind::Super2Stret)
        }),
        ("objc_retain", |context, words| ok(context.retain(words(0))?)),
        ("objc_retainAutoreleasedReturnValue", |context, words| {
            ok(context.retain(words(0))?)
        }),
        ("objc_release", |context, words| context.release(words(0)).map(|_| 0)),
        ("objc_autorelease", |context, words| ok(context.autorelease(words(0))?)),
        ("objc_autoreleaseReturnValue", |context, words| {
            ok(context.autorelease(words(0))?)
        }),
        ("objc_retainAutorelease", |context, words| {
            ok(context.autorelease(context.retain(words(0))?)?)
        }),
        ("objc_retainAutoreleaseReturnValue", |context, words| {
            ok(context.autorelease(context.retain(words(0))?)?)
        }),
        ("objc_retainBlock", |context, words| ok(block_copy(context, words(0))?)),
        ("objc_storeStrong", ownership::store_strong),
        // Weak references are tracked per object and zeroed when a game object deallocs.
        ("objc_storeWeak", |context, words| {
            ok(ownership::store_weak(context, words(0), words(1)))
        }),
        ("objc_initWeak", |context, words| {
            ok(ownership::store_weak(context, words(0), words(1)))
        }),
        ("objc_loadWeak", |context, words| ok(context.word(words(0)))),
        ("objc_loadWeakRetained", |context, words| {
            ownership::load_weak_retained(context, words(0))
        }),
        ("objc_destroyWeak", |context, words| {
            ok(ownership::store_weak(context, words(0), 0))
        }),
        ("objc_copyWeak", |context, words| {
            ownership::store_weak(context, words(0), context.word(words(1)));
            ok(0)
        }),
        ("objc_moveWeak", |context, words| {
            ownership::store_weak(context, words(0), context.word(words(1)));
            ownership::store_weak(context, words(1), 0);
            ok(0)
        }),
        ("objc_getProperty", ownership::get_property),
        ("objc_setProperty", ownership::set_property),
        ("objc_setProperty_atomic", |context, words| {
            ownership::set_property_with(context, words(0), words(3), words(2), 0)
        }),
        ("objc_setProperty_nonatomic", |context, words| {
            ownership::set_property_with(context, words(0), words(3), words(2), 0)
        }),
        ("objc_setProperty_atomic_copy", |context, words| {
            ownership::set_property_with(context, words(0), words(3), words(2), 1)
        }),
        ("objc_setProperty_nonatomic_copy", |context, words| {
            ownership::set_property_with(context, words(0), words(3), words(2), 1)
        }),
        ("objc_copyStruct", |context, words| {
            let bytes = context.g.read(words(1), words(2));
            context.g.write(words(0), &bytes);
            ok(0)
        }),
        ("objc_autoreleasePoolPush", ownership::pool_push),
        ("objc_autoreleasePoolPop", ownership::pool_pop),
        ("objc_sync_enter", |context, words| {
            ownership::host_object_call(context, "_objc_sync_enter", words(0))
        }),
        ("objc_sync_exit", |context, words| {
            ownership::host_object_call(context, "_objc_sync_exit", words(0))
        }),
        ("objc_enumerationMutation", |_, _| {
            Err("a collection changed while it was being enumerated".into())
        }),
        // objc_exception_throw needs the engine (registered by wire.rs via exceptions.rs).
        ("NSSetUncaughtExceptionHandler", |_, words| {
            exceptions::set_uncaught_handler(words(0));
            ok(0)
        }),
        ("NSGetUncaughtExceptionHandler", |_, _| {
            ok(exceptions::uncaught_handler())
        }),
        ("dispatch_once", dispatch::once),
        ("dispatch_once_f", dispatch::once_function),
        ("dispatch_async", dispatch::run_async),
        ("dispatch_sync", dispatch::run_sync),
        ("dispatch_barrier_async", dispatch::barrier_async),
        ("dispatch_barrier_sync", dispatch::barrier_sync),
        ("dispatch_apply", dispatch::apply),
        ("dispatch_get_global_queue", dispatch::global_queue),
        ("dispatch_queue_create", dispatch::queue_create),
        ("dispatch_set_target_queue", dispatch::set_target_queue),
        ("dispatch_release", |_, _| ok(0)),
        ("dispatch_retain", |_, _| ok(0)),
        ("dispatch_get_current_queue", dispatch::current_queue),
        ("dispatch_time", dispatch::time),
        ("dispatch_walltime", dispatch::walltime),
        ("dispatch_after", dispatch::after),
        ("dispatch_suspend", dispatch::suspend),
        ("dispatch_resume", dispatch::resume),
        ("dispatch_semaphore_create", dispatch::semaphore_create),
        ("dispatch_semaphore_signal", dispatch::semaphore_signal),
        ("dispatch_semaphore_wait", dispatch::semaphore_wait),
        ("dispatch_source_create", dispatch::source_create),
        ("dispatch_source_set_event_handler", dispatch::source_set_event_handler),
        (
            "dispatch_source_set_cancel_handler",
            dispatch::source_set_cancel_handler,
        ),
        ("dispatch_source_set_timer", dispatch::source_set_timer),
        ("dispatch_source_cancel", dispatch::source_cancel),
        ("dispatch_source_testcancel", dispatch::source_testcancel),
        ("dispatch_source_get_data", dispatch::source_get_data),
        ("dispatch_group_create", dispatch::group_create),
        ("dispatch_group_enter", dispatch::group_enter),
        ("dispatch_group_leave", dispatch::group_leave),
        ("dispatch_group_wait", dispatch::group_wait),
        ("dispatch_group_notify", dispatch::group_notify),
        ("dispatch_group_async", dispatch::group_async),
        ("objc_getAssociatedObject", ownership::get_associated),
        ("objc_setAssociatedObject", ownership::set_associated),
        ("objc_removeAssociatedObjects", |context, words| {
            ownership::remove_associated(context, words(0)).map(|_| 0)
        }),
        ("objc_getClass", |context, words| {
            ok(reflection::class_named(context, &context.cstr(words(0))))
        }),
        ("objc_lookUpClass", |context, words| {
            ok(reflection::class_named(context, &context.cstr(words(0))))
        }),
        ("objc_getMetaClass", |context, words| {
            let class = reflection::class_named(context, &context.cstr(words(0)));
            ok(if class == 0 { 0 } else { context.word(class) })
        }),
        ("objc_getRequiredClass", reflection_extras::required_class),
        ("objc_getClassList", reflection_extras::get_class_list),
        ("objc_copyClassList", reflection_extras::copy_class_list),
        (
            "objc_copyClassNamesForImage",
            reflection_extras::copy_class_names_for_image,
        ),
        ("objc_allocateClassPair", reflection_protocols::allocate_class_pair),
        ("objc_registerClassPair", reflection_protocols::register_class_pair),
        ("objc_disposeClassPair", reflection_protocols::dispose_class_pair),
        ("objc_readClassPair", reflection_protocols::read_class_pair),
        ("class_isMetaClass", reflection_extras::is_meta_class),
        ("object_getIndexedIvars", reflection_extras::object_indexed_ivars),
        ("NSClassFromString", |context, words| {
            let text = context.lock().object_text(context.g, words(0)).unwrap_or_default();
            ok(reflection::class_named(context, &text))
        }),
        ("NSStringFromClass", |context, words| {
            let name = class_name(context, words(0));
            reflection::make_string(context, &name)
        }),
        ("NSSelectorFromString", |context, words| {
            let text = context.lock().object_text(context.g, words(0)).unwrap_or_default();
            ok(if text.is_empty() { 0 } else { context.name(&text) })
        }),
        ("NSStringFromSelector", |context, words| {
            let name = context.lock().selector_name(context.g, words(0));
            reflection::make_string(context, &name)
        }),
        ("sel_registerName", |context, words| {
            ok(context.name(&context.cstr(words(0))))
        }),
        ("sel_getUid", |context, words| ok(context.name(&context.cstr(words(0))))),
        ("sel_getName", |_, words| ok(words(0))),
        ("object_getClass", |context, words| {
            ok(if words(0) == 0 { 0 } else { context.word(words(0)) })
        }),
        // nil has no class, and an object keeps the one it has when the new one is Nil.
        ("object_setClass", |context, words| {
            if words(0) == 0 {
                return ok(0);
            }
            let before = context.word(words(0));
            if words(1) != 0 {
                context.set_word(words(0), words(1));
            }
            ok(before)
        }),
        ("object_getClassName", |context, words| {
            let name = if words(0) == 0 {
                "nil".to_string()
            } else {
                class_name(context, context.word(words(0)))
            };
            ok(context.name(&name))
        }),
        ("class_getName", |context, words| {
            ok(context.name(&class_name(context, words(0))))
        }),
        ("class_getSuperclass", |context, words| {
            ok(superclass(context, words(0)))
        }),
        ("class_getInstanceSize", |context, words| {
            let size = context.lock().classes.class(words(0)).map(|entry| entry.instance_size);
            ok(size.unwrap_or_else(|| reflection::framework_instance_size(context, words(0))))
        }),
        ("class_getInstanceVariable", reflection::instance_variable),
        ("class_copyIvarList", reflection_extras::copy_ivar_list),
        ("ivar_getOffset", |context, words| {
            ok(context.word(context.word(words(0))))
        }),
        ("ivar_getName", |context, words| ok(context.word(words(0) + 4))),
        ("ivar_getTypeEncoding", |context, words| ok(context.word(words(0) + 8))),
        // Plain stores and loads at the ivar's offset (matches Apple's unknown-ownership path).
        ("object_getIvar", |context, words| {
            ok(if words(0) == 0 || words(1) == 0 {
                0
            } else {
                context.word(words(0) + context.word(context.word(words(1))))
            })
        }),
        ("object_setIvar", |context, words| {
            if words(0) != 0 && words(1) != 0 {
                context.set_word(words(0) + context.word(context.word(words(1))), words(2));
            }
            ok(0)
        }),
        // Ivar layouts only mattered for garbage collection, which iOS never shipped.
        ("class_getIvarLayout", |_, _| ok(0)),
        ("class_addMethod", reflection::add_method),
        ("class_replaceMethod", reflection_extras::replace_method),
        ("class_copyMethodList", reflection_extras::copy_method_list),
        (
            "class_getMethodImplementation",
            reflection_extras::method_implementation,
        ),
        (
            "class_getMethodImplementation_stret",
            reflection_extras::method_implementation,
        ),
        ("class_getInstanceMethod", |context, words| {
            reflection::method(context, words(0), words(1))
        }),
        ("class_getClassMethod", |context, words| {
            reflection::method(
                context,
                if words(0) == 0 { 0 } else { context.word(words(0)) },
                words(1),
            )
        }),
        ("method_getImplementation", |context, words| {
            ok(if words(0) == 0 { 0 } else { context.word(words(0) + 8) })
        }),
        ("method_setImplementation", reflection_extras::set_method_implementation),
        (
            "method_exchangeImplementations",
            reflection_extras::exchange_method_implementations,
        ),
        (
            "method_getNumberOfArguments",
            reflection_extras::method_number_of_arguments,
        ),
        ("method_copyReturnType", reflection_extras::method_copy_return_type),
        ("method_getReturnType", reflection_extras::method_get_return_type),
        ("method_copyArgumentType", reflection_extras::method_copy_argument_type),
        ("method_getArgumentType", reflection_extras::method_get_argument_type),
        (
            "method_getTypeEncoding",
            |context, words| ok(context.word(words(0) + 4)),
        ),
        ("method_getName", |context, words| ok(context.word(words(0)))),
        ("objc_getProtocol", reflection_protocols::get_protocol),
        ("objc_copyProtocolList", reflection_protocols::copy_protocol_list),
        ("protocol_getName", reflection_protocols::protocol_get_name),
        (
            "protocol_copyProtocolList",
            reflection_protocols::protocol_copy_protocol_list,
        ),
        (
            "protocol_copyMethodDescriptionList",
            reflection_protocols::protocol_copy_method_descriptions,
        ),
        ("protocol_isEqual", reflection_protocols::protocol_is_equal),
        (
            "protocol_conformsToProtocol",
            reflection_protocols::protocol_conforms_to_protocol,
        ),
        ("protocol_getMethodDescription", reflection::method_description),
        ("class_copyProtocolList", reflection_protocols::class_copy_protocol_list),
        ("class_addProtocol", reflection_protocols::class_add_protocol),
        (
            "class_conformsToProtocol",
            reflection_protocols::class_conforms_to_protocol,
        ),
        ("class_copyPropertyList", reflection::copy_property_list),
        ("class_getProperty", reflection::class_property),
        ("property_getName", |context, words| {
            ok(if words(0) == 0 { 0 } else { context.word(words(0)) })
        }),
        ("property_getAttributes", |context, words| {
            ok(if words(0) == 0 { 0 } else { context.word(words(0) + 4) })
        }),
        (
            "property_copyAttributeValue",
            reflection_extras::property_copy_attribute_value,
        ),
        (
            "property_copyAttributeList",
            reflection_extras::property_copy_attribute_list,
        ),
        ("NSAllocateObject", |context, words| {
            if words(0) == 0 {
                return ok(0);
            }
            let object = context.lock().allocate(context.g, words(0), words(1))?;
            construct_pending(context.bridge, context.g)?;
            ok(object)
        }),
        // Zones are only tokens (every allocation uses the one heap): return a fixed block.
        ("NSDefaultMallocZone", |context, _| {
            static ZONE: OnceLock<u32> = OnceLock::new();
            ok(*ZONE.get_or_init(|| {
                let zone = context.g.alloc_permanent(DEFAULT_ZONE_BYTES);
                context.g.write(zone, &[0; DEFAULT_ZONE_BYTES as usize]);
                zone
            }))
        }),
        ("NSGetSizeAndAlignment", get_size_and_alignment),
        ("_Block_copy", |context, words| ok(block_copy(context, words(0))?)),
        ("_Block_release", |context, words| {
            block_release(context, words(0)).map(|_| 0)
        }),
        ("_Block_object_assign", blocks::block_object_assign),
        ("_Block_object_dispose", blocks::block_object_dispose),
    ]
}

/// Dispatches Objective-C or Foundation C function `name` against `words`.
pub fn call_function(context: &Ctx, name: &str, words: Words) -> Result<u64, String> {
    static TABLE: OnceLock<FxHashMap<&'static str, ObjcFn>> = OnceLock::new();
    let table = TABLE.get_or_init(|| functions().iter().copied().collect());
    if let Some(handler) = table.get(name) {
        return handler(context, words);
    }
    if let Some(result) = super::bridge::call_bound_method(context.bridge, context.g, name, words) {
        return result;
    }
    let &(_, encoding, varargs) = HOST_FUNCTIONS
        .iter()
        .find(|entry| entry.0 == name)
        .ok_or_else(|| format!("{name} is not an Objective-C runtime function"))?;
    let (address, _) = symbols::lookup(&format!("_{name}")).ok_or_else(|| format!("the host layer has no {name}"))?;
    let signature = Signature::parse(encoding)?;
    let options = HostCallOptions {
        varargs,
        ..Default::default()
    };
    let result = call_host_function(context.bridge, context.g, address, &signature, options, words)?;
    Ok(u64::from(result.r0) | u64::from(result.r1) << 32)
}

/// Handles `objc_msgSend*` calls from guest code and annotates errors with the selector name.
pub(super) fn send(context: &Ctx, words: Words, kind: SendKind) -> Result<u64, String> {
    let keep_going = KEEP_GOING.load(Ordering::Relaxed);
    let result =
        skip_missing(send_from_guest(context.bridge, context.g, kind, words), keep_going).map_err(|error| {
            let stret = matches!(kind, SendKind::Stret | SendKind::Super2Stret);
            let name = context.lock().selector_name(context.g, words(u32::from(stret) + 1));
            format!("{error} (message {name})")
        })?;
    Ok(u64::from(result.r0) | u64::from(result.r1) << 32)
}

/// Skips missing-method errors when `keep_going` is set, logging once per method and returning 0.
///
/// Every non-missing failure, or any missing method when `keep_going` is false, propagates as an
/// error to halt the guest call.
pub(super) fn skip_missing(result: Result<GuestRet, String>, keep_going: bool) -> Result<GuestRet, String> {
    match result {
        Err(error) if keep_going && error.starts_with(MISSING_METHOD) => {
            // Extract "-[Class selector:]" from "missing method -[Class selector:]: why".
            let rest = &error[MISSING_METHOD.len()..];
            let name = rest.split(": ").next().unwrap_or(rest);
            let formatted = if name.ends_with(']') {
                name.to_string()
            } else {
                format!("{name}]")
            };
            if runtime::note_missing_method(&formatted) {
                crate::log!("ERROR: {error}; skipped, the game got 0");
            }
            Ok(GuestRet { r0: 0, r1: 0 })
        }
        other => other,
    }
}

fn ok(value: u32) -> Result<u64, String> {
    Ok(u64::from(value))
}

/// Implements `NSGetSizeAndAlignment(type, &size, &alignment)` using armv7 sizes.
fn get_size_and_alignment(context: &Ctx, words: Words) -> Result<u64, String> {
    let (types, size, align) = (words(0), words(1), words(2));
    if types == 0 {
        return ok(0);
    }
    let text = context.cstr(types);
    let (parsed_type, consumed) = parse_one(&text)?;
    if size != 0 {
        context.set_word(size, parsed_type.guest_size());
    }
    if align != 0 {
        context.set_word(align, parsed_type.guest_align());
    }
    ok(types + consumed as u32)
}
