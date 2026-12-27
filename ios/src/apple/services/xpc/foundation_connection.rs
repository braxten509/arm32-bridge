//! Foundation `NSXPCConnection` and its forwarding remote-object proxy.
//!
//! Used by `super::foundation_xpc::register`. Pairs client and server connections created from
//! an `NSXPCListenerEndpoint`, dispatches messages via `NSInvocation`, and invokes error blocks.
//!
//! Uses `super::foundation_xpc`, `crate::apple::core_data::invocation`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, done_blocks, object,
//! properties}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: connection/proxy keys, `register`, `NSXPCConnection` lifecycle and
//! handlers, and the forwarding proxy methods.

use std::cell::Cell;

use super::foundation_xpc::{
    CURRENT_CONNECTION, ENDPOINT_OWNER_KEY, INSTANCE_SIZE, LISTENER_ACTIVE_KEY, LISTENER_DELEGATE_KEY, STATE_ACTIVE,
    STATE_INVALIDATED, STATE_SUSPENDED,
};
use crate::apple::core_data::invocation;
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, call_block, BlockHeader};

const XPC_CONNECTION_INVALID: isize = 4099;
const PROXY_CLASS: &str = "GamebridgeXPCProxy";

const CONNECTION_SERVICE_KEY: &str = "xpcConnectionServiceName";
const CONNECTION_ENDPOINT_KEY: &str = "xpcConnectionEndpoint";
const CONNECTION_EXPORTED_INTERFACE_KEY: &str = "xpcExportedInterface";
const CONNECTION_EXPORTED_OBJECT_KEY: &str = "xpcExportedObject";
const CONNECTION_REMOTE_INTERFACE_KEY: &str = "xpcRemoteInterface";
const CONNECTION_PEER_KEY: &str = "xpcPeerConnection";
const CONNECTION_INTERRUPTION_KEY: &str = "xpcInterruptionHandler";
const CONNECTION_INVALIDATION_KEY: &str = "xpcInvalidationHandler";
const CONNECTION_STATE_KEY: &str = "xpcConnectionState";
const PROXY_CONNECTION_KEY: &str = "xpcProxyConnection";
const PROXY_ERROR_HANDLER_KEY: &str = "xpcProxyErrorHandler";

/// Registers `NSXPCConnection` and its forwarding proxy class.
pub(super) fn register() {
    let proxy = define_class(PROXY_CLASS, "NSObject", INSTANCE_SIZE);
    methods(
        proxy,
        &[
            ("methodSignatureForSelector:", proxy_method_signature as usize),
            ("forwardInvocation:", proxy_forward_invocation as usize),
        ],
    );

    let connection = define_class("NSXPCConnection", "NSObject", INSTANCE_SIZE);
    class_methods(connection, &[("currentConnection", connection_current as usize)]);
    methods(
        connection,
        &[
            ("initWithServiceName:", connection_init_service as usize),
            ("initWithServiceName:options:", connection_init_service_options as usize),
            (
                "initWithMachServiceName:options:",
                connection_init_service_options as usize,
            ),
            ("initWithListenerEndpoint:", connection_init_endpoint as usize),
            ("serviceName", connection_service_name as usize),
            ("endpoint", connection_endpoint as usize),
            ("exportedInterface", connection_exported_interface as usize),
            ("setExportedInterface:", connection_set_exported_interface as usize),
            ("exportedObject", connection_exported_object as usize),
            ("setExportedObject:", connection_set_exported_object as usize),
            ("remoteObjectInterface", connection_remote_interface as usize),
            ("setRemoteObjectInterface:", connection_set_remote_interface as usize),
            ("remoteObjectProxy", connection_remote_proxy as usize),
            (
                "remoteObjectProxyWithErrorHandler:",
                connection_remote_proxy_error as usize,
            ),
            (
                "synchronousRemoteObjectProxyWithErrorHandler:",
                connection_remote_proxy_error as usize,
            ),
            ("interruptionHandler", connection_interruption_handler as usize),
            ("setInterruptionHandler:", connection_set_interruption_handler as usize),
            ("invalidationHandler", connection_invalidation_handler as usize),
            ("setInvalidationHandler:", connection_set_invalidation_handler as usize),
            ("resume", connection_resume as usize),
            ("activate", connection_resume as usize),
            ("suspend", connection_suspend as usize),
            ("invalidate", connection_invalidate as usize),
            ("scheduleSendBarrierBlock:", connection_barrier as usize),
            ("auditSessionIdentifier", connection_audit_session as usize),
            ("processIdentifier", connection_process_identifier as usize),
            ("effectiveUserIdentifier", connection_effective_uid as usize),
            ("effectiveGroupIdentifier", connection_effective_gid as usize),
        ],
    );
}

// ----- NSXPCConnection & Proxy -----

extern "C" fn connection_current(_: Class, _: Sel) -> Id {
    CURRENT_CONNECTION.with(Cell::get)
}

extern "C" fn connection_init_service(this: Id, _: Sel, name: Id) -> Id {
    let copied = if name == 0 { 0 } else { runtime::send(name, "copy", &[]) };
    property_set_object(this, CONNECTION_SERVICE_KEY, copied);
    if copied != 0 {
        counted::release(copied);
    }
    property_set(this, CONNECTION_STATE_KEY, STATE_SUSPENDED);
    this
}

extern "C" fn connection_init_service_options(this: Id, _: Sel, name: Id, _options: usize) -> Id {
    connection_init_service(this, 0, name)
}

extern "C" fn connection_init_endpoint(this: Id, _: Sel, endpoint: Id) -> Id {
    property_set_object(this, CONNECTION_ENDPOINT_KEY, endpoint);
    property_set(this, CONNECTION_STATE_KEY, STATE_SUSPENDED);
    this
}

extern "C" fn connection_service_name(this: Id, _: Sel) -> Id {
    property_get(this, CONNECTION_SERVICE_KEY).unwrap_or(0) as Id
}

extern "C" fn connection_endpoint(this: Id, _: Sel) -> Id {
    property_get(this, CONNECTION_ENDPOINT_KEY).unwrap_or(0) as Id
}

extern "C" fn connection_exported_interface(this: Id, _: Sel) -> Id {
    property_get(this, CONNECTION_EXPORTED_INTERFACE_KEY).unwrap_or(0) as Id
}

extern "C" fn connection_set_exported_interface(this: Id, _: Sel, interface: Id) {
    property_set_object(this, CONNECTION_EXPORTED_INTERFACE_KEY, interface);
}

extern "C" fn connection_exported_object(this: Id, _: Sel) -> Id {
    property_get(this, CONNECTION_EXPORTED_OBJECT_KEY).unwrap_or(0) as Id
}

extern "C" fn connection_set_exported_object(this: Id, _: Sel, object: Id) {
    property_set_object(this, CONNECTION_EXPORTED_OBJECT_KEY, object);
}

extern "C" fn connection_remote_interface(this: Id, _: Sel) -> Id {
    property_get(this, CONNECTION_REMOTE_INTERFACE_KEY).unwrap_or(0) as Id
}

extern "C" fn connection_set_remote_interface(this: Id, _: Sel, interface: Id) {
    property_set_object(this, CONNECTION_REMOTE_INTERFACE_KEY, interface);
}

fn replace_block_property(this: Id, key: &'static str, block: usize) {
    let previous = property_get(this, key).unwrap_or(0) as usize;
    let copied = if block == 0 {
        0
    } else {
        block_copy(block as *mut BlockHeader) as usize
    };
    property_set(this, key, copied as u64);
    if previous != 0 {
        block_release(previous as *mut BlockHeader);
    }
}

extern "C" fn connection_interruption_handler(this: Id, _: Sel) -> usize {
    property_get(this, CONNECTION_INTERRUPTION_KEY).unwrap_or(0) as usize
}

extern "C" fn connection_set_interruption_handler(this: Id, _: Sel, handler: usize) {
    replace_block_property(this, CONNECTION_INTERRUPTION_KEY, handler);
}

extern "C" fn connection_invalidation_handler(this: Id, _: Sel) -> usize {
    property_get(this, CONNECTION_INVALIDATION_KEY).unwrap_or(0) as usize
}

extern "C" fn connection_set_invalidation_handler(this: Id, _: Sel, handler: usize) {
    replace_block_property(this, CONNECTION_INVALIDATION_KEY, handler);
}

extern "C" fn connection_resume(this: Id, _: Sel) {
    if property_get(this, CONNECTION_STATE_KEY).unwrap_or(0) == STATE_INVALIDATED {
        return;
    }
    property_set(this, CONNECTION_STATE_KEY, STATE_ACTIVE);
    let already_paired = property_get(this, CONNECTION_PEER_KEY).unwrap_or(0) as Id;
    if already_paired != 0 {
        return;
    }
    let endpoint = property_get(this, CONNECTION_ENDPOINT_KEY).unwrap_or(0) as Id;
    let listener = if endpoint != 0 {
        property_get(endpoint, ENDPOINT_OWNER_KEY).unwrap_or(0) as Id
    } else {
        0
    };
    if listener == 0 || property_get(listener, LISTENER_ACTIVE_KEY).unwrap_or(0) != STATE_ACTIVE {
        return;
    }
    let delegate = property_get(listener, LISTENER_DELEGATE_KEY).unwrap_or(0) as Id;
    if delegate == 0 || !runtime::responds(delegate, "listener:shouldAcceptNewConnection:") {
        return;
    }
    let server = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSXPCConnection")),
        "init",
        &[],
    );
    property_set(this, CONNECTION_PEER_KEY, server as u64);
    property_set(server, CONNECTION_PEER_KEY, this as u64);
    let accepted = runtime::send(delegate, "listener:shouldAcceptNewConnection:", &[listener, server]) & 0xFF != 0;
    if !accepted {
        property_set(this, CONNECTION_PEER_KEY, 0);
        property_set(server, CONNECTION_PEER_KEY, 0);
        connection_invalidate(server, 0);
    }
}

extern "C" fn connection_suspend(this: Id, _: Sel) {
    if property_get(this, CONNECTION_STATE_KEY).unwrap_or(0) == STATE_ACTIVE {
        property_set(this, CONNECTION_STATE_KEY, STATE_SUSPENDED);
    }
}

extern "C" fn connection_invalidate(this: Id, _: Sel) {
    if property_get(this, CONNECTION_STATE_KEY).unwrap_or(0) == STATE_INVALIDATED {
        return;
    }
    property_set(this, CONNECTION_STATE_KEY, STATE_INVALIDATED);
    let peer = property_get(this, CONNECTION_PEER_KEY).unwrap_or(0) as Id;
    property_set(this, CONNECTION_PEER_KEY, 0);
    let handler = property_get(this, CONNECTION_INVALIDATION_KEY).unwrap_or(0) as usize;
    if handler != 0 {
        unsafe { call_block(handler) };
    }
    if peer != 0 {
        property_set(peer, CONNECTION_PEER_KEY, 0);
        let peer_handler = property_get(peer, CONNECTION_INVALIDATION_KEY).unwrap_or(0) as usize;
        if peer_handler != 0 {
            unsafe { call_block(peer_handler) };
        }
    }
}

extern "C" fn connection_barrier(_this: Id, _: Sel, block: usize) {
    if block != 0 {
        done_blocks::tell_words(block, [0; 3], Vec::new());
    }
}

extern "C" fn connection_audit_session(_this: Id, _: Sel) -> i32 {
    0
}

extern "C" fn connection_process_identifier(_this: Id, _: Sel) -> i32 {
    unsafe { libc::getpid() }
}

extern "C" fn connection_effective_uid(_this: Id, _: Sel) -> u32 {
    unsafe { libc::geteuid() }
}

extern "C" fn connection_effective_gid(_this: Id, _: Sel) -> u32 {
    unsafe { libc::getegid() }
}

fn make_proxy(connection: Id, error_handler: usize) -> Id {
    let proxy = runtime::alloc_instance(runtime::class_named(PROXY_CLASS));
    property_set_object(proxy, PROXY_CONNECTION_KEY, connection);
    if error_handler != 0 {
        replace_block_property(proxy, PROXY_ERROR_HANDLER_KEY, error_handler);
    }
    counted::autorelease(proxy)
}

extern "C" fn connection_remote_proxy(this: Id, _: Sel) -> Id {
    make_proxy(this, 0)
}

extern "C" fn connection_remote_proxy_error(this: Id, _: Sel, handler: usize) -> Id {
    make_proxy(this, handler)
}

fn peer_target(proxy: Id) -> Option<(Id, Id)> {
    let connection = property_get(proxy, PROXY_CONNECTION_KEY).unwrap_or(0) as Id;
    if connection == 0 || property_get(connection, CONNECTION_STATE_KEY).unwrap_or(0) != STATE_ACTIVE {
        return None;
    }
    let peer = property_get(connection, CONNECTION_PEER_KEY).unwrap_or(0) as Id;
    if peer == 0 || property_get(peer, CONNECTION_STATE_KEY).unwrap_or(0) != STATE_ACTIVE {
        return None;
    }
    let target = property_get(peer, CONNECTION_EXPORTED_OBJECT_KEY).unwrap_or(0) as Id;
    (target != 0).then_some((peer, target))
}

extern "C" fn proxy_method_signature(this: Id, _: Sel, selector: Sel) -> Id {
    if let Some((_, target)) = peer_target(this) {
        let found = runtime::send(target, "methodSignatureForSelector:", &[selector]);
        if found != 0 {
            return found;
        }
    }
    let selector_name = runtime::lock().sel_name(selector);
    let arguments = selector_name.chars().filter(|&letter| letter == ':').count();
    let mut encoding = String::from("v@:");
    for _ in 0..arguments {
        encoding.push('@');
    }
    let class = runtime::class_named("NSMethodSignature");
    let raw = std::ffi::CString::new(encoding).unwrap_or_default();
    runtime::send(class, "signatureWithObjCTypes:", &[raw.as_ptr() as usize])
}

extern "C" fn proxy_forward_invocation(this: Id, _: Sel, message: Id) {
    if let Some((peer, target)) = peer_target(this) {
        let previous = CURRENT_CONNECTION.with(|slot| slot.replace(peer));
        runtime::send(message, "invokeWithTarget:", &[target]);
        CURRENT_CONNECTION.with(|slot| slot.set(previous));
        return;
    }
    let handler = property_get(this, PROXY_ERROR_HANDLER_KEY).unwrap_or(0) as usize;
    if handler != 0 {
        let error = extras::error(
            "NSCocoaErrorDomain",
            XPC_CONNECTION_INVALID,
            "The connection to the service was invalidated.",
        );
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        invoke(handler, error);
    }
    let _ = invocation::invocation_result(message);
}
