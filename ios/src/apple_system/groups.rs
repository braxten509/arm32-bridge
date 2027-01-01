//! Dispatch groups: tracked pending work counts, waits, and completion notifications.
//!
//! Used by `super::register` and `super::mach` tests; games call these `dispatch_group_*`
//! functions to wait for or chain asynchronous work. Uses `super::mach` for queues, blocks,
//! and deadlines, and `crate::loader::symbols` for leaking block descriptors and registration.
//!
//! Main parts, in order: block flag constants, `Group` state types, `dispatch_group_*`
//! entry points, `GroupBlock` wrapper for `dispatch_group_async`, tests, and `register`.

use super::mach::{self, BlockHeader, ObjectKind};
use crate::apple::shared::counted;
use crate::apple_objects::runtime;
use crate::loader::symbols::{leak, Registry};
use std::sync::{Condvar, Mutex};

const BLOCK_NEEDS_FREE: i32 = 1 << 24;
const BLOCK_HAS_COPY_DISPOSE: i32 = 1 << 25;
/// Byte offset of the boxed `Group` pointer inside an `OS_dispatch_group` instance.
const GROUP_OFFSET: usize = 8;

struct Group {
    state: Mutex<GroupState>,
    empty: Condvar,
}

#[derive(Default)]
struct GroupState {
    count: i64,
    /// How many times the count reached zero: a wait ends once this moves,
    /// even if new work entered before the waiter woke (as libdispatch's).
    emptied: u64,
    /// (queue, copied block) to send once the count is zero.
    notify: Vec<(usize, usize)>,
}

fn group(handle: usize) -> &'static Group {
    unsafe { &*(*((handle + GROUP_OFFSET) as *const *const Group)) }
}

fn clean_up_group(object: usize) {
    let pointer = unsafe {
        let slot = (object + GROUP_OFFSET) as *mut *mut Group;
        std::mem::replace(&mut *slot, std::ptr::null_mut())
    };
    if !pointer.is_null() {
        drop(unsafe { Box::from_raw(pointer) });
    }
}

/// Creates a new `OS_dispatch_group` Objective-C object backed by a heap `Group`.
pub(crate) extern "C" fn dispatch_group_create() -> usize {
    let state = Box::into_raw(Box::new(Group {
        state: Mutex::new(GroupState::default()),
        empty: Condvar::new(),
    }));
    let class = mach::object_classes::class_of_kind(ObjectKind::Group);
    if class == 0 {
        return leak([0usize, state as usize]);
    }
    let object = runtime::alloc_instance(class);
    unsafe { *((object + GROUP_OFFSET) as *mut *mut Group) = state };
    counted::track(object, clean_up_group);
    object
}

/// As in Apple's libdispatch, a group with work in it keeps itself until the last leave, so its creator
/// may let go of it right after asking to be told.
extern "C" fn dispatch_group_enter(handle: usize) {
    let mut state = group(handle).state.lock().unwrap();
    state.count += 1;
    if state.count == 1 {
        counted::retain(handle);
    }
}

extern "C" fn dispatch_group_leave(handle: usize) {
    let group = group(handle);
    let (ready, was_entered) = {
        let mut state = group.state.lock().unwrap();
        let was_entered = state.count > 0;
        state.count -= 1;
        if state.count < 0 {
            crate::log!(
                "dispatch_group_leave without a matching enter (Apple stops the program here); count kept at 0"
            );
            state.count = 0;
        }
        if state.count > 0 {
            return;
        }
        state.emptied += 1;
        (std::mem::take(&mut state.notify), was_entered)
    };
    group.empty.notify_all();
    for (queue, block) in ready {
        mach::send_copied(queue, block);
        counted::release(queue);
    }
    // Last, since this may free the group.
    if was_entered {
        counted::release(handle);
    }
}

/// 0 once the group is (or has been, since the call) empty, KERN_OPERATION_TIMED_OUT if `timeout` passed first.
pub(crate) extern "C" fn dispatch_group_wait(handle: usize, timeout: u64) -> isize {
    let group = group(handle);
    let deadline = mach::deadline_nanos(timeout);
    let mut state = group.state.lock().unwrap();
    if state.count == 0 {
        return 0;
    }
    let started = state.emptied;
    while state.emptied == started {
        #[cfg(feature = "own_tests")]
        crate::apple::shared::test_gate::about_to_block();
        match deadline {
            None => state = group.empty.wait(state).unwrap(),
            Some(at) => {
                let now = mach::now_nanos();
                if now >= at {
                    return mach::TIMED_OUT as isize;
                }
                state = group
                    .empty
                    .wait_timeout(state, std::time::Duration::from_nanos(at - now))
                    .unwrap()
                    .0;
            }
        }
    }
    0
}

pub(crate) extern "C" fn dispatch_group_notify(handle: usize, queue: usize, block: usize) {
    let copy = mach::block_copy(block as *mut BlockHeader) as usize;
    let mut state = group(handle).state.lock().unwrap();
    if state.count == 0 {
        drop(state);
        mach::send_copied(queue, copy);
    } else {
        // Held until the block is sent.
        counted::retain(queue);
        state.notify.push((queue, copy));
    }
}

/// The block dispatch_group_async sends (a heap block the queue releases
/// once run): runs the work, releases it, then leaves the group, in
/// libdispatch's order.
#[repr(C)]
struct GroupBlock {
    header: BlockHeader,
    group: usize,
    /// The copied game block, 0 once it ran.
    work: usize,
}

extern "C" fn run_group_block(block: usize) {
    let block = block as *mut GroupBlock;
    let (work, group) = unsafe { (std::mem::replace(&mut (*block).work, 0), (*block).group) };
    unsafe { mach::call_block(work) };
    mach::block_release(work as *mut BlockHeader);
    dispatch_group_leave(group);
}

extern "C" fn copy_group_block(_destination: usize, _source: usize) {}

/// Its last release: the work, if it never ran, goes too.
extern "C" fn dispose_group_block(block: usize) {
    mach::block_release(unsafe { (*(block as *const GroupBlock)).work } as *mut BlockHeader);
}

pub(crate) extern "C" fn dispatch_group_async(handle: usize, queue: usize, block: usize) {
    static DESCRIPTOR: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let descriptor = *DESCRIPTOR.get_or_init(|| {
        leak([
            0usize,
            std::mem::size_of::<GroupBlock>(),
            copy_group_block as usize,
            dispose_group_block as usize,
        ])
    }) as *const [usize; 4];
    let isa = mach::MALLOC_BLOCK_CLASS.load(std::sync::atomic::Ordering::Relaxed);
    dispatch_group_enter(handle);
    let runner = GroupBlock {
        header: BlockHeader {
            isa,
            flags: BLOCK_NEEDS_FREE | BLOCK_HAS_COPY_DISPOSE | 2,
            reserved: 0,
            invoke: run_group_block as usize,
            descriptor,
        },
        group: handle,
        work: mach::block_copy(block as *mut BlockHeader) as usize,
    };
    let copy = unsafe { libc::malloc(std::mem::size_of::<GroupBlock>()) as *mut GroupBlock };
    unsafe { copy.write(runner) };
    mach::send_copied(queue, copy as usize);
}

extern "C" fn group_async_function(group: usize, queue: usize, context: usize, function: usize) {
    let block = mach::function_block(context, function);
    dispatch_group_async(group, queue, block);
    mach::block_release(block as *mut BlockHeader);
}

extern "C" fn group_notify_function(group: usize, queue: usize, context: usize, function: usize) {
    let block = mach::function_block(context, function);
    dispatch_group_notify(group, queue, block);
    mach::block_release(block as *mut BlockHeader);
}

pub fn register(registry: &mut Registry) {
    registry.function("dispatch_group_async_f", group_async_function as usize);
    registry.function("dispatch_group_notify_f", group_notify_function as usize);
    registry.function("dispatch_group_create", dispatch_group_create as usize);
    registry.function("dispatch_group_enter", dispatch_group_enter as usize);
    registry.function("dispatch_group_leave", dispatch_group_leave as usize);
    registry.function("dispatch_group_wait", dispatch_group_wait as usize);
    registry.function("dispatch_group_notify", dispatch_group_notify as usize);
    registry.function("dispatch_group_async", dispatch_group_async as usize);
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use crate::apple::shared::test_gate::{open_when_blocking, Gate, HANG_LIMIT};
    use std::sync::Arc;

    #[own_test]
    fn wait_ends_when_work_finished_even_if_new_work_entered_since() {
        let group = dispatch_group_create();
        dispatch_group_enter(group);
        let (done, finished) = std::sync::mpsc::channel();
        let waiting = Arc::new(Gate::new());
        let waiter = waiting.clone();
        std::thread::spawn(move || {
            open_when_blocking(&waiter);
            done.send(dispatch_group_wait(group, !0)).unwrap();
        });
        waiting.wait(); // the waiter sleeps at count 1
                        // The group empties, then new work enters before the waiter wakes up.
        dispatch_group_leave(group);
        dispatch_group_enter(group);
        let answer = finished.recv_timeout(HANG_LIMIT);
        dispatch_group_leave(group);
        assert_eq!(answer, Ok(0), "the wait ends: the group was empty after it began");
    }

    /// A wait that times out answers KERN_OPERATION_TIMED_OUT (49), as Apple's.
    #[own_test]
    fn timed_out_wait_answers_49() {
        let group = dispatch_group_create();
        dispatch_group_enter(group);
        // A time that has already come when the wait looks at it.
        assert_eq!(dispatch_group_wait(group, mach::now_nanos()), 49);
        dispatch_group_leave(group);
    }
}
