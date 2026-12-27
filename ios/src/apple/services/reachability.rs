//! `SCNetworkReachability`: can a host be reached, and telling the game when that changes.
//!
//! Registered by `super::register`; `super::connectivity` calls `changed`, and the 32-bit layer
//! `set_callback`. Uses `connectivity` for the answer, and run loops and queues for the news.
//!
//! Main parts, in order: `Route` and `State`, `register`, making one, flags, and the callbacks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use super::{connectivity, network::support};
use crate::apple::core_data::{run_loop, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

type Callback = dyn Fn(Id, u32) + Send + Sync;
type Targets = HashMap<Id, State>;

#[derive(Clone)]
enum Route {
    RunLoop(Id, String),
    Queue(Arc<Queue>),
}

struct Queue(Id);

impl Drop for Queue {
    fn drop(&mut self) {
        counted::release(self.0);
    }
}

#[derive(Default)]
struct State {
    callback: Option<Arc<Callback>>,
    routes: Vec<Route>,
    last_flags: Option<u32>,
    pending: bool,
    loopback: bool,
}

#[repr(C)]
struct CallbackContext {
    version: isize,
    info: usize,
    retain: Option<extern "C" fn(usize) -> usize>,
    release: Option<extern "C" fn(usize)>,
    describe: usize,
}

struct Context {
    info: usize,
    release: Option<extern "C" fn(usize)>,
}

impl Drop for Context {
    fn drop(&mut self) {
        if let Some(release) = self.release {
            release(self.info);
        }
    }
}

static CLASS: OnceLock<Class> = OnceLock::new();
static TARGETS: Mutex<Option<Targets>> = Mutex::new(None);

fn targets() -> MutexGuard<'static, Option<Targets>> {
    TARGETS.lock().unwrap_or_else(|closed| closed.into_inner())
}

pub(super) fn register(registry: &mut Registry) {
    let class = support::define_network_class("SCNetworkReachability");
    CLASS.set(class).ok();
    registry.function("SCNetworkReachabilityCreateWithName", create_with_name as usize);
    registry.function("SCNetworkReachabilityCreateWithAddress", create_with_address as usize);
    registry.function("SCNetworkReachabilityCreateWithAddressPair", create_pair as usize);
    registry.function("SCNetworkReachabilityGetTypeID", type_identifier as usize);
    registry.function("SCNetworkReachabilityGetFlags", get_flags as usize);
    registry.function("SCNetworkReachabilitySetCallback", set_native_callback as usize);
    registry.function("SCNetworkReachabilityScheduleWithRunLoop", schedule as usize);
    registry.function("SCNetworkReachabilityUnscheduleFromRunLoop", unschedule as usize);
    registry.function("SCNetworkReachabilitySetDispatchQueue", set_queue as usize);
}

extern "C" fn type_identifier() -> usize {
    CLASS.get().copied().map_or(0, crate::apple::shared::type_ids::register)
}

const LOOPBACK_FLAGS: u32 = 2 | (1 << 16) | (1 << 17);

fn is_loopback_name(name: usize) -> bool {
    if name == 0 {
        return false;
    }
    let text = unsafe { std::ffi::CStr::from_ptr(name as *const libc::c_char) }.to_string_lossy();
    matches!(text.as_ref(), "127.0.0.1" | "localhost" | "::1")
}

fn is_loopback_address(address: usize) -> bool {
    if address == 0 {
        return false;
    }
    unsafe {
        let raw = address as *const u8;
        let family = *raw.add(1);
        if family == libc::AF_INET as u8 {
            // `sockaddr_in`: bytes 4..8 are the IPv4 address in network byte order.
            *raw.add(4) == 127
        } else if family == libc::AF_INET6 as u8 {
            let bytes = std::slice::from_raw_parts(raw.add(8), 16);
            bytes[..15].iter().all(|&byte| byte == 0) && bytes[15] == 1
        } else {
            false
        }
    }
}

fn allocate_target(loopback: bool) -> Id {
    let Some(&class) = CLASS.get() else {
        return 0;
    };
    let target = runtime::alloc_instance(class);
    counted::track(target, cleanup);
    targets().get_or_insert_with(HashMap::new).insert(
        target,
        State {
            loopback,
            ..State::default()
        },
    );
    target
}

extern "C" fn create_with_name(_allocator: Id, name: usize) -> Id {
    if name == 0 {
        return 0;
    }
    allocate_target(is_loopback_name(name))
}

extern "C" fn create_with_address(_allocator: Id, address: usize) -> Id {
    if address == 0 {
        return 0;
    }
    allocate_target(is_loopback_address(address))
}

extern "C" fn create_pair(_allocator: Id, local: usize, remote: usize) -> Id {
    if (local | remote) == 0 {
        return 0;
    }
    allocate_target(is_loopback_address(remote) || (remote == 0 && is_loopback_address(local)))
}

fn cleanup(target: Id) {
    let old = targets().as_mut().and_then(|all| all.remove(&target));
    drop(old);
    runtime::object_finished(target);
}

fn flags(path: connectivity::Path) -> u32 {
    match path {
        connectivity::Path::Unavailable => 0,
        connectivity::Path::Cellular => 2 | (1 << 18),
        _ => 2,
    }
}

extern "C" fn get_flags(target: Id, output: *mut u32) -> bool {
    if output.is_null() {
        return false;
    }
    let Some(is_loopback) = targets()
        .as_ref()
        .and_then(|all| all.get(&target).map(|state| state.loopback))
    else {
        return false;
    };
    let value = if is_loopback {
        LOOPBACK_FLAGS
    } else {
        flags(connectivity::current())
    };
    unsafe { *output = value };
    true
}

extern "C" fn set_native_callback(
    target: Id,
    callback: Option<extern "C" fn(Id, u32, usize)>,
    context: *const CallbackContext,
) -> bool {
    if !context.is_null() && unsafe { (*context).version } != 0 {
        return false;
    }
    let callback = callback.map(|call| {
        let held = if context.is_null() {
            Context { info: 0, release: None }
        } else {
            let context = unsafe { &*context };
            Context {
                info: context.retain.map_or(context.info, |retain| retain(context.info)),
                release: context.release,
            }
        };
        Arc::new(move |target, flags| call(target, flags, held.info())) as Arc<Callback>
    });
    set_callback(target, callback)
}

impl Context {
    fn info(&self) -> usize {
        self.info
    }
}

/// Used by the 32-bit bridge with an adapted callback and context.
pub(crate) fn set_callback(target: Id, callback: Option<Arc<Callback>>) -> bool {
    let previous = {
        let mut locked = targets();
        let Some(state) = locked.as_mut().and_then(|all| all.get_mut(&target)) else {
            return false;
        };
        state.last_flags = None;
        std::mem::replace(&mut state.callback, callback)
    };
    drop(previous);
    schedule_update(target, connectivity::current());
    true
}

extern "C" fn schedule(target: Id, run_loop: Id, mode: Id) -> bool {
    if run_loop == 0 || mode == 0 {
        return false;
    }
    let route = Route::RunLoop(run_loop, string::get(mode));
    {
        let mut locked = targets();
        let Some(state) = locked.as_mut().and_then(|all| all.get_mut(&target)) else {
            return false;
        };
        if state.routes.iter().any(|route| matches!(route, Route::Queue(_))) {
            return false;
        }
        if !state.routes.iter().any(|other| same(other, &route)) {
            state.routes.push(route.clone());
        }
    }
    // Also wake a new destination if an old mode has yet to service the pending change.
    let path = connectivity::current();
    schedule_update(target, path);
    post(target, route);
    true
}

extern "C" fn unschedule(target: Id, run_loop: Id, mode: Id) -> bool {
    let route = Route::RunLoop(run_loop, string::get(mode));
    let mut locked = targets();
    let Some(state) = locked.as_mut().and_then(|all| all.get_mut(&target)) else {
        return false;
    };
    let before = state.routes.len();
    state.routes.retain(|other| !same(other, &route));
    state.routes.len() != before
}

extern "C" fn set_queue(target: Id, queue: Id) -> bool {
    let replacement = if queue == 0 {
        Vec::new()
    } else {
        vec![Route::Queue(Arc::new(Queue(counted::retain(queue))))]
    };
    let previous = {
        let mut locked = targets();
        let Some(state) = locked.as_mut().and_then(|all| all.get_mut(&target)) else {
            return false;
        };
        if state.routes.iter().any(|route| matches!(route, Route::RunLoop(..))) {
            return false;
        }
        state.last_flags = None;
        state.pending = false;
        std::mem::replace(&mut state.routes, replacement)
    };
    drop(previous);
    schedule_update(target, connectivity::current());
    true
}

fn same(first: &Route, second: &Route) -> bool {
    match (first, second) {
        (Route::Queue(first), Route::Queue(second)) => Arc::ptr_eq(first, second),
        (Route::RunLoop(first, mode), Route::RunLoop(second, other)) => first == second && mode == other,
        _ => false,
    }
}

#[cfg(target_os = "android")]
pub(super) fn changed(path: connectivity::Path) {
    let ids: Vec<Id> = targets().iter().flat_map(|all| all.keys().copied()).collect();
    for target in ids {
        schedule_update(target, path);
    }
}

fn schedule_update(target: Id, path: connectivity::Path) {
    let routes = {
        let mut locked = targets();
        let Some(state) = locked.as_mut().and_then(|all| all.get_mut(&target)) else {
            return;
        };
        if state.pending || state.callback.is_none() || state.routes.is_empty() || state.last_flags == Some(flags(path))
        {
            return;
        }
        state.pending = true;
        state.routes.clone()
    };
    for route in routes {
        post(target, route);
    }
}

fn post(target: Id, route: Route) {
    let expected = route.clone();
    let work = move || {
        let current = flags(connectivity::current());
        let callback = {
            let mut locked = targets();
            let Some(state) = locked.as_mut().and_then(|all| all.get_mut(&target)) else {
                return;
            };
            if !state.pending || !state.routes.iter().any(|route| same(route, &expected)) {
                return;
            }
            state.pending = false;
            if state.last_flags == Some(current) || counted::try_retain_live(target) != Some(true) {
                return;
            }
            state.last_flags = Some(current);
            state.callback.clone()
        };
        if let Some(callback) = callback {
            callback(target, current);
        }
        counted::release(target);
    };
    match route {
        Route::Queue(queue) => support::dispatch_closure(queue.0, work),
        Route::RunLoop(target, mode) => {
            run_loop::post_to_object(target, run_loop::Work::Source(vec![mode], Box::new(work)))
        }
    }
}
