//! Unit tests for 32-bit Apple Blocks heap promotion, atomic refcounts, and host lifetime bridging.
//!
//! Run by `cargo test` as a companion module of `objects::functions`. Exercises `_Block_copy`,
//! `_Block_release`, `_Block_object_assign`/`dispose`, `BLOCK_BYREF_CALLER` pass-through,
//! concurrent multi-thread refcounting, saturated counts, and host block copy/dispose hooks.
//! Uses `objects::{bridge, convert, mirror, testing}`, `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: host block-keeper fixtures, heap copy and invoke test, byref pass-through
//! test, atomic/saturated refcount test, and host-owned block lifetime test.

use super::super::bridge::{
    dispatch_from_host, fallback_block_signature, set_block_owner, set_wrapper_fallback_signature, Bridge, GuestSide,
    Special, BLOCK_HAS_COPY_DISPOSE, BLOCK_HAS_SIGNATURE, BLOCK_IS_GLOBAL, BLOCK_NEEDS_FREE,
};
use super::super::convert::{HostArgs, HostFrame};
use super::super::mirror;
use super::super::testing::Fake;
use super::{block_to_host, block_to_host_with_signature, call_function, Ctx};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;
use guest32_image::ObjcMetadata32;
use std::sync::Mutex;

static KEPT: Mutex<usize> = Mutex::new(0);

extern "C" fn host_sort(this: Id, _: Sel, block: usize) -> Id {
    // Runs the comparator immediately and retains nothing.
    let invoke = unsafe { *((block + 16) as *const usize) };
    let mut args = HostArgs::default();
    args.x[..3].copy_from_slice(&[block as u64, 5, 6]);
    mirror::call_host(invoke, &args);
    this
}

extern "C" fn host_keep(_: Id, _: Sel, block: usize) {
    *KEPT.lock().unwrap() = mach::block_copy(block as *mut _) as usize;
}

#[own_test]
fn blocks_copy_to_the_heap_and_run_when_the_host_calls_them() {
    let guest = Fake::new();
    let bridge: &'static Mutex<Bridge> =
        Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
    let (stack_isa, malloc_isa, global_isa) = (guest.words(&[0; 5]), guest.words(&[0; 5]), guest.words(&[0; 5]));
    {
        let mut bridge_guard = bridge.lock().unwrap();
        bridge_guard.set_special(stack_isa, Special::StackBlock);
        bridge_guard.set_special(malloc_isa, Special::MallocBlock);
        bridge_guard.set_special(global_isa, Special::GlobalBlock);
    }
    let context = Ctx { bridge, g: guest };
    let call = |name: &str, words: &[u32]| {
        let read_word = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        call_function(&context, name, &read_word).unwrap() as u32
    };
    // A stack block capturing one int (100), with signature `int (^)(int, int)`.
    let signature = guest.text("i12@?0i4i8");
    let descriptor = guest.words(&[0, 24, signature]);
    let block = guest.words(&[stack_isa, 1 << 30, 0, 0x4001, descriptor, 100]);
    let heap = call("_Block_copy", &[block]);
    assert_ne!(heap, block);
    assert_eq!(guest.u32_at(heap), malloc_isa);
    assert_eq!(guest.u32_at(heap + 4) & 0xffff, 2);
    assert_eq!(guest.u32_at(heap + 20), 100);
    assert_eq!(call("_Block_copy", &[heap]), heap);
    assert_eq!(guest.u32_at(heap + 4) & 0xffff, 4);
    call("_Block_release", &[heap]);
    assert_eq!(guest.u32_at(heap + 4) & 0xffff, 2);

    // The host gets a wrapper whose invoke calls the guest block's invoke function.
    let static_guest: &'static Fake = guest;
    guest.code(0x4001, move |words| {
        u64::from(words[1] + words[2] + static_guest.u32_at(words[0] + 20))
    });
    let host_block = bridge.lock().unwrap().host_object_for(guest, heap).unwrap();
    let invoke = unsafe { *((host_block + 16) as *const usize) };
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame| {
        dispatch_from_host(bridge, static_guest, frame).unwrap()
    }));
    let mut args = HostArgs::default();
    args.x[..3].copy_from_slice(&[host_block as u64, 5, 6]);
    assert_eq!(mirror::call_host(invoke, &args).x[0] as u32, 111);
    // The host wrapper retains its own reference even after the guest releases its copy.
    assert_eq!(guest.u32_at(heap + 4) & 0xffff, 4);
    call("_Block_release", &[heap]);
    assert!(
        !guest.freed.lock().unwrap().contains(&heap),
        "the host still holds the block"
    );
    assert_eq!(mirror::call_host(invoke, &args).x[0] as u32, 111);
    // Messages to a guest block: copy retains it, release drops it.
    let copy_selector = bridge.lock().unwrap().guest_selector(guest, "copy");
    assert_eq!(call("objc_msgSend", &[heap, copy_selector]), heap);
    assert_eq!(guest.u32_at(heap + 4) & 0xffff, 4);
}

/// Verifies `BLOCK_BYREF_CALLER | BLOCK_FIELD_IS_BLOCK` (135) assigns without copying or releasing.
#[own_test]
fn block_in_byref_variable_is_neither_copied_nor_released() {
    let guest = Fake::new();
    let bridge: &'static Mutex<Bridge> =
        Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
    let (stack_isa, malloc_isa) = (guest.words(&[0; 5]), guest.words(&[0; 5]));
    {
        let mut bridge_guard = bridge.lock().unwrap();
        bridge_guard.set_special(stack_isa, Special::StackBlock);
        bridge_guard.set_special(malloc_isa, Special::MallocBlock);
    }
    let call = move |name: &str, words: &[u32]| {
        let read_word = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        call_function(&Ctx { bridge, g: guest }, name, &read_word).unwrap() as u32
    };
    let descriptor = guest.words(&[0, 20]);
    let block = guest.words(&[stack_isa, 0, 0, 0x4301, descriptor]);
    let slot = guest.words(&[0]);
    call("_Block_object_assign", &[slot, block, 135]);
    assert_eq!(guest.u32_at(slot), block, "the block was copied");
    let heap = guest.words(&[malloc_isa, BLOCK_NEEDS_FREE | 2, 0, 0x4301, descriptor]);
    call("_Block_object_dispose", &[heap, 135]);
    assert_eq!(guest.u32_at(heap + 4) & 0xfffe, 2, "the block was released");
}

#[own_test]
fn block_counts_change_atomically_and_saturated_counts_stay() {
    let guest = Fake::new();
    let bridge: &'static Mutex<Bridge> =
        Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
    let malloc_isa = guest.words(&[0; 5]);
    bridge.lock().unwrap().set_special(malloc_isa, Special::MallocBlock);
    let call = move |name: &str, words: &[u32]| {
        let read_word = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        call_function(&Ctx { bridge, g: guest }, name, &read_word).unwrap() as u32
    };
    let descriptor = guest.words(&[0, 20]);
    let count = |address: u32| guest.u32_at(address) & 0xfffe;
    // Concurrent copies and releases across threads preserve the exact reference count.
    let heap = guest.words(&[malloc_isa, BLOCK_NEEDS_FREE | 2, 0, 0x4301, descriptor]);
    let threads: Vec<_> = (0..8)
        .map(|_| {
            std::thread::spawn(move || {
                for _ in 0..20_000 {
                    call("_Block_copy", &[heap]);
                    call("_Block_release", &[heap]);
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(count(heap + 4), 2, "no reference was lost or added");
    assert!(
        !guest.freed.lock().unwrap().contains(&heap),
        "a live block was never freed"
    );
    // A saturated refcount never changes and never frees.
    let pinned = guest.words(&[malloc_isa, BLOCK_NEEDS_FREE | 0xfffe, 0, 0x4301, descriptor]);
    call("_Block_release", &[pinned]);
    call("_Block_copy", &[pinned]);
    assert_eq!(count(pinned + 4), 0xfffe);
    assert!(!guest.freed.lock().unwrap().contains(&pinned));
    // Same saturation semantics for a heap __block struct { isa, forwarding, flags, size }.
    let byref = guest.words(&[0, 0, BLOCK_NEEDS_FREE | 0xfffe, 16]);
    guest.put_words(byref + 4, &[byref]);
    call("_Block_object_dispose", &[byref, 8]);
    let slot = guest.words(&[0]);
    call("_Block_object_assign", &[slot, byref, 8]);
    assert_eq!((count(byref + 8), guest.u32_at(slot)), (0xfffe, byref));
    assert!(!guest.freed.lock().unwrap().contains(&byref));
}

#[own_test]
fn exported_blocks_live_as_long_as_their_host_owners() {
    let host_class = {
        let mut state = runtime::lock();
        let class = state.define_class("G32HostKeeper", 0, 16);
        let (sort, keep) = (
            state.sel("sortedArrayUsingComparator:"),
            state.sel("setCompletionHandler:"),
        );
        state.add_method(class, sort, host_sort as usize);
        state.add_method(class, keep, host_keep as usize);
        class
    };
    let guest = Fake::new();
    let bridge: &'static Mutex<Bridge> =
        Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
    let (stack_isa, malloc_isa) = (guest.words(&[0; 5]), guest.words(&[0; 5]));
    {
        let mut bridge_guard = bridge.lock().unwrap();
        bridge_guard.set_special(stack_isa, Special::StackBlock);
        bridge_guard.set_special(malloc_isa, Special::MallocBlock);
    }
    let context = Ctx { bridge, g: guest };
    let call = |name: &str, words: &[u32]| {
        let read_word = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        call_function(&context, name, &read_word).unwrap() as u32
    };
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame| dispatch_from_host(bridge, guest, frame).unwrap()));
    set_block_owner(guest);
    let runs: &'static Mutex<u32> = Box::leak(Box::new(Mutex::new(0)));
    guest.code(0x4101, move |words| {
        *runs.lock().unwrap() += 1;
        u64::from(words[1] + words[2])
    });
    let descriptor = guest.words(&[0, 20, guest.text("i12@?0i4i8")]);
    let heap = call(
        "_Block_copy",
        &[guest.words(&[stack_isa, 1 << 30, 0, 0x4101, descriptor])],
    );
    let count = || guest.u32_at(heap + 4) & 0xffff;
    assert_eq!(count(), 2);
    let keeper = bridge
        .lock()
        .unwrap()
        .guest_object(guest, runtime::alloc_instance(host_class))
        .unwrap();
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(guest, name);
    // Used synchronously during the call: wrapper drops its reference afterwards.
    call("objc_msgSend", &[keeper, selector("sortedArrayUsingComparator:"), heap]);
    assert_eq!(
        (*runs.lock().unwrap(), count()),
        (1, 2),
        "the call's wrapper let go of the block"
    );
    // Retained by the host via Block_copy: that copy holds a reference until disposed.
    call("objc_msgSend", &[keeper, selector("setCompletionHandler:"), heap]);
    assert_eq!(count(), 4);
    call("_Block_release", &[heap]);
    assert!(!guest.freed.lock().unwrap().contains(&heap));
    let kept = *KEPT.lock().unwrap();
    let invoke = unsafe { *((kept + 16) as *const usize) };
    let mut args = HostArgs::default();
    args.x[..3].copy_from_slice(&[kept as u64, 1, 2]);
    assert_eq!(mirror::call_host(invoke, &args).x[0] as u32, 3);
    // Disposing the host copy releases and frees the underlying guest heap block.
    let dispose: extern "C" fn(usize) =
        unsafe { std::mem::transmute(*((*((kept + 24) as *const usize) + 24) as *const usize)) };
    dispose(kept);
    assert!(guest.freed.lock().unwrap().contains(&heap));
}

#[own_test]
fn signatureless_blocks_use_api_fallback_signatures() {
    let guest = Fake::new();
    let bridge: &'static Mutex<Bridge> =
        Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
    let (stack_isa, malloc_isa, global_isa) = (guest.words(&[0; 5]), guest.words(&[0; 5]), guest.words(&[0; 5]));
    {
        let mut bridge_guard = bridge.lock().unwrap();
        bridge_guard.set_special(stack_isa, Special::StackBlock);
        bridge_guard.set_special(malloc_isa, Special::MallocBlock);
        bridge_guard.set_special(global_isa, Special::GlobalBlock);
    }
    let context = Ctx { bridge, g: guest };
    let call = |name: &str, words: &[u32]| {
        let read_word = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        call_function(&context, name, &read_word).unwrap() as u32
    };
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    set_block_owner(guest);

    // GCC 4.2 style descriptor: BLOCK_HAS_SIGNATURE | BLOCK_HAS_COPY_DISPOSE with a null signature slot.
    let copy_helper = 0x4501;
    let dispose_helper = 0x4511;
    let invoke_null_signature = 0x4521;
    guest.code(copy_helper, |_| 0);
    guest.code(dispose_helper, |_| 0);
    let captured_argument: &'static Mutex<u32> = Box::leak(Box::new(Mutex::new(0)));
    guest.code(invoke_null_signature, move |words| {
        *captured_argument.lock().unwrap() = words[1];
        0
    });
    let descriptor = guest.words(&[0, 20, copy_helper, dispose_helper, 0]);
    let flags = BLOCK_HAS_SIGNATURE | BLOCK_HAS_COPY_DISPOSE;
    let stack_block = guest.words(&[stack_isa, flags, 0, invoke_null_signature, descriptor]);
    let heap_block = call("_Block_copy", &[stack_block]);

    // Without an API fallback, dispatch reports a missing signature rather than an empty-string parse error.
    let raw_wrapper = bridge.lock().unwrap().host_object_for(guest, heap_block).unwrap();
    let mut missing_frame = HostFrame::default();
    missing_frame.x[0] = raw_wrapper as u64;
    let error = dispatch_from_host(bridge, guest, &mut missing_frame).unwrap_err();
    assert!(error.contains("no type signature"), "unexpected error: {error}");

    // With a fallback signature attached, a host _Block_copy preserves it and delivers the integer argument.
    set_wrapper_fallback_signature(raw_wrapper, c"v@?i");
    let copied_wrapper = mach::block_copy(raw_wrapper as *mut _) as usize;
    let mut typed_frame = HostFrame::default();
    typed_frame.x[0] = copied_wrapper as u64;
    typed_frame.x[1] = 42;
    dispatch_from_host(bridge, guest, &mut typed_frame).unwrap();
    assert_eq!(*captured_argument.lock().unwrap(), 42);
    mach::block_release(copied_wrapper as *mut _);

    // A global block lacking BLOCK_HAS_SIGNATURE exported via block_to_host defaults to `void (^)(void)`.
    let global_runs: &'static Mutex<u32> = Box::leak(Box::new(Mutex::new(0)));
    let invoke_global = 0x4531;
    guest.code(invoke_global, move |_| {
        *global_runs.lock().unwrap() += 1;
        0
    });
    let global_descriptor = guest.words(&[0, 20]);
    let global_block = guest.words(&[global_isa, BLOCK_IS_GLOBAL, 0, invoke_global, global_descriptor]);
    let global_wrapper = block_to_host(&context, global_block).unwrap();
    let mut global_frame = HostFrame::default();
    global_frame.x[0] = global_wrapper as u64;
    dispatch_from_host(bridge, guest, &mut global_frame).unwrap();
    assert_eq!(*global_runs.lock().unwrap(), 1);

    // Passing a null-signature stack block through a framework selector attaches its fallback automatically.
    let host_class = {
        let mut state = runtime::lock();
        let class = state.define_class("SignaturelessBlockKeeper", 0, 16);
        let keep = state.sel("setCompletionHandler:");
        state.add_method(class, keep, host_keep as usize);
        class
    };
    let keeper = bridge
        .lock()
        .unwrap()
        .guest_object(guest, runtime::alloc_instance(host_class))
        .unwrap();
    let set_handler = bridge.lock().unwrap().guest_selector(guest, "setCompletionHandler:");
    *KEPT.lock().unwrap() = 0;
    call("objc_msgSend", &[keeper, set_handler, stack_block]);
    let kept = *KEPT.lock().unwrap();
    assert_ne!(kept, 0);
    let mut selector_frame = HostFrame::default();
    selector_frame.x[0] = kept as u64;
    selector_frame.x[1] = 99;
    dispatch_from_host(bridge, guest, &mut selector_frame).unwrap();
    assert_eq!(*captured_argument.lock().unwrap(), 99);
    mach::block_release(kept as *mut _);
    // Promoting a signatureless stack block via block_to_host_with_signature survives stack clobbering.
    let clobbered_stack = guest.words(&[stack_isa, flags, 0, invoke_null_signature, descriptor]);
    let promoted = block_to_host_with_signature(&context, clobbered_stack, c"v@?i").unwrap();
    let promoted_copy = mach::block_copy(promoted as *mut _) as usize;
    guest.write(clobbered_stack + 12, &0u32.to_le_bytes());
    let mut promoted_frame = HostFrame::default();
    promoted_frame.x[0] = promoted_copy as u64;
    promoted_frame.x[1] = 77;
    dispatch_from_host(bridge, guest, &mut promoted_frame).unwrap();
    assert_eq!(*captured_argument.lock().unwrap(), 77);
    mach::block_release(promoted_copy as *mut _);
    call("_Block_release", &[heap_block]);
}

#[own_test]
fn generated_fallback_block_signatures_resolve_conflicts_and_subclasses() {
    crate::loader::run::setup();
    assert_eq!(
        fallback_block_signature("NSArray", "enumerateObjectsUsingBlock:", 2),
        Some(c"v@?@I^c")
    );
    assert_eq!(
        fallback_block_signature("NSMutableArray", "enumerateObjectsUsingBlock:", 2),
        Some(c"v@?@I^c")
    );
    assert_eq!(
        fallback_block_signature("NSSet", "enumerateObjectsUsingBlock:", 2),
        Some(c"v@?@^c")
    );
    assert_eq!(
        fallback_block_signature("NSMutableSet", "enumerateObjectsUsingBlock:", 2),
        Some(c"v@?@^c")
    );
    assert_eq!(
        fallback_block_signature("NSCountedSet", "enumerateObjectsUsingBlock:", 2),
        Some(c"v@?@^c")
    );
    assert_eq!(
        fallback_block_signature("NSDictionary", "enumerateKeysAndObjectsUsingBlock:", 2),
        Some(c"v@?@@^c")
    );
    assert_eq!(
        fallback_block_signature("NSArray", "sortedArrayUsingComparator:", 2),
        Some(c"i@?@@")
    );
    assert_eq!(
        fallback_block_signature("UIView", "animateWithDuration:animations:completion:", 3),
        Some(c"v@?")
    );
    assert_eq!(
        fallback_block_signature("UIView", "animateWithDuration:animations:completion:", 4),
        Some(c"v@?c")
    );
    assert_eq!(
        fallback_block_signature("AVPlayer", "seekToTime:completionHandler:", 3),
        Some(c"v@?c")
    );
    assert_eq!(
        fallback_block_signature("AVPlayer", "addPeriodicTimeObserverForInterval:queue:usingBlock:", 4),
        Some(c"v@?{CMTime=qiIq}")
    );
    assert_eq!(
        fallback_block_signature("SLComposeViewController", "setCompletionHandler:", 2),
        Some(c"v@?i")
    );
    assert_eq!(
        fallback_block_signature("UIActivityViewController", "setCompletionHandler:", 2),
        Some(c"v@?@c")
    );
    assert_eq!(
        fallback_block_signature(
            "UIView",
            "animateKeyframesWithDuration:delay:options:animations:completion:",
            6
        ),
        Some(c"v@?c")
    );
}
