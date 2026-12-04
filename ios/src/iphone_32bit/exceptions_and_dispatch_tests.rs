//! Unit tests for 32-bit Objective-C exceptions, dispatch queues, GIL waiting, and variadic sends.
//!
//! Run by `cargo test` via `super::exceptions_and_dispatch_tests`. Uses `super::test_support`,
//! `super::objects`, `crate::apple::{core_data, shared}`, `crate::apple_objects::runtime`, and
//! `arm32_bridge::{engine::runtime, iphone_32bit}`.
//!
//! Main parts, in order: `guest_exception` helper, Objective-C throw/catch/barrier tests, Grand
//! Central Dispatch queue tests, GIL-mode run-loop yield test, and variadic method-dispatch test.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Ret, Uc};
use arm32_bridge::iphone_32bit;

use super::objects::bridge::{dispatch_from_host, set_block_owner, Bridge, GuestSide, Special};
use super::objects::exceptions::{Barrier, BARRIER};
use super::objects::functions::{call_function, Ctx};
use super::objects::mirror;
use super::objects::testing::Fake;
use super::objects::wire::{test_bridge, Translator};
use super::test_support::{alloc, call, call_stub, cstring, cxx, guest_export, setup};
use crate::apple::core_data::{exception, run_loop, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self as objc, Id, Sel};
use crate::loader::symbols;

/// Creates a host `NSException` and returns its bridged 32-bit guest object address.
fn guest_exception(name: &str, reason: &str) -> u32 {
    let class = objc::class_named("NSException");
    let host = objc::send(
        class,
        "exceptionWithName:reason:userInfo:",
        &[string::make(name), string::make(reason), 0],
    );
    test_bridge().lock().unwrap().guest_object(&Translator, host).unwrap()
}

#[test]
fn an_uncaught_objc_exception_runs_the_games_handler_then_stops() {
    static HANDLED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    fn handler(_uc: &mut Uc, args: &mut Args) -> Ret {
        HANDLED.lock().unwrap().push(args.u32());
        Ret::Void
    }
    cxx();
    let exception = guest_exception("TestException", "thrown on purpose");
    iphone_32bit::register_function("test_uncaught_handler", handler);
    let handler = runtime::stub_for("test_uncaught_handler");
    call("NSSetUncaughtExceptionHandler", [handler, 0, 0, 0], &[]);
    assert_eq!(call("NSGetUncaughtExceptionHandler", [0; 4], &[]).0, handler);
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    // objc_exception_throw forwards into guest __cxa_throw and stops at the terminate handler.
    let result = runtime::call_guest(uc, runtime::stub_for("objc_exception_throw"), &[exception]);
    uc.get_data_mut().fault = None;
    let error = result.expect_err("an uncaught exception stops the program");
    assert!(
        error.contains("uncaught Objective-C exception: TestException: thrown on purpose"),
        "{error}"
    );
    let handled = HANDLED.lock().unwrap().clone();
    assert!(
        handled.contains(&exception),
        "the game's handler ran first, with the exception {exception:#x}: {handled:x?}"
    );
}

#[test]
fn raise_and_raise_format_from_game_code_throw_through_the_guest_runtime() {
    cxx();
    let exception = guest_exception("RaisedException", "raised on purpose");
    let (raise, raise_format, class, name, format) = {
        let mut bridge = test_bridge().lock().unwrap();
        (
            bridge.guest_selector(&Translator, "raise"),
            bridge.guest_selector(&Translator, "raise:format:"),
            bridge.framework_class(&Translator, "NSException").0,
            bridge
                .guest_object(&Translator, string::make("FormatException"))
                .unwrap(),
            bridge
                .guest_object(&Translator, string::make("value %d of %s"))
                .unwrap(),
        )
    };
    let text = cstring("ten");
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let send = runtime::stub_for("objc_msgSend");
    let result = runtime::call_guest(uc, send, &[exception, raise]);
    uc.get_data_mut().fault = None;
    let error = result.expect_err("an uncaught exception stops the program");
    assert!(
        error.contains("uncaught Objective-C exception: RaisedException: raised on purpose"),
        "{error}"
    );
    let result = runtime::call_guest(uc, send, &[class, raise_format, name, format, 42, text]);
    uc.get_data_mut().fault = None;
    let error = result.expect_err("an uncaught exception stops the program");
    assert!(
        error.contains("uncaught Objective-C exception: FormatException: value 42 of ten"),
        "{error}"
    );
}

/// Verifies that an exception raised in host code reaches the game as a guest Objective-C throw.
#[test]
fn host_raises_reach_game_code_as_game_throws() {
    cxx();
    let (object, value_for_key, key) = {
        let mut bridge = test_bridge().lock().unwrap();
        let host = objc::send(objc::send(objc::class_named("NSObject"), "alloc", &[]), "init", &[]);
        (
            bridge.guest_object(&Translator, host).unwrap(),
            bridge.guest_selector(&Translator, "valueForKey:"),
            bridge.guest_object(&Translator, string::make("nope")).unwrap(),
        )
    };
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let result = runtime::call_guest(uc, runtime::stub_for("objc_msgSend"), &[object, value_for_key, key]);
    uc.get_data_mut().fault = None;
    let error = result.expect_err("the raise reaches the game");
    assert!(
        error.contains("uncaught Objective-C exception: NSUnknownKeyException"),
        "{error}"
    );
}

/// Verifies warm barriers reuse their cached personality without relocking the shared stub table.
#[test]
fn warm_exception_barriers_do_not_relock_the_stub_table() {
    setup();
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let personality = runtime::stub_for(BARRIER);
    let top = uc.get_data().tls_block + 18 * 4;
    let original_top = mem().read_u32(top);
    let original_depth = uc.get_data().depth;
    // Warm both reusable contexts before holding the shared stub table.
    let outer = Barrier::push(uc);
    let inner = Barrier::push(uc);
    assert_eq!(inner.pop(), None);
    assert_eq!(outer.pop(), None);
    // Holding shared() forbids re-locking; repeated barriers must reuse the cached personality.
    let shared = runtime::shared();
    for depth in 0..3 {
        uc.get_data_mut().depth = depth;
        let outer = Barrier::push(uc);
        let outer_at = mem().read_u32(top);
        assert_eq!(mem().read_u32(outer_at + 24), personality);
        assert_eq!(mem().read_u32(outer_at + 36), runtime::next_return_trap(uc));
        uc.get_data_mut().depth = depth + 1;
        let inner = Barrier::push(uc);
        let inner_at = mem().read_u32(top);
        assert_ne!(inner_at, outer_at);
        assert_eq!(mem().read_u32(inner_at), outer_at);
        assert_eq!(mem().read_u32(inner_at + 24), personality);
        assert_eq!(mem().read_u32(inner_at + 36), runtime::next_return_trap(uc));
        assert_eq!(inner.pop(), None);
        assert_eq!(mem().read_u32(top), outer_at);
        assert_eq!(outer.pop(), None);
        assert_eq!(mem().read_u32(top), original_top);
    }
    drop(shared);
    uc.get_data_mut().depth = original_depth;
}

/// Verifies a guest exception escaping a host-invoked guest call stops at the host barrier.
#[test]
fn game_exceptions_stop_at_the_host_call_they_escape() {
    static OUTER_ASKED: AtomicU32 = AtomicU32::new(0);
    fn outer_personality(_uc: &mut Uc, _: &mut Args) -> Ret {
        OUTER_ASKED.fetch_add(1, Ordering::SeqCst);
        Ret::U32(8) // _URC_CONTINUE_UNWIND
    }
    cxx();
    let class = objc::class_named("NSException");
    let host = objc::send(
        class,
        "exceptionWithName:reason:userInfo:",
        &[string::make("Escaping"), 0, 0],
    );
    let exception = test_bridge().lock().unwrap().guest_object(&Translator, host).unwrap();
    iphone_32bit::register_function("test_outer_personality", outer_personality);
    let top = {
        let _gil = runtime::hold_gil();
        runtime::engine().get_data().tls_block + 18 * 4
    };
    let outer = alloc(64);
    mem().write_u32(outer, mem().read_u32(top));
    mem().write_u32(outer + 24, runtime::stub_for("test_outer_personality"));
    mem().write_u32(top, outer);
    let (result, raised) =
        exception::catching(|| Translator.call(runtime::stub_for("objc_exception_throw"), &[exception]));
    let left = mem().read_u32(top);
    mem().write_u32(top, mem().read_u32(outer));
    {
        let _gil = runtime::hold_gil();
        runtime::engine().get_data_mut().fault = None;
    }
    assert!(result.is_ok(), "the call ends at the host: {result:?}");
    assert_eq!(raised, Some(host), "the host has the game's exception");
    assert_eq!(
        OUTER_ASKED.load(Ordering::SeqCst),
        0,
        "unwinding never reached the outer game frame"
    );
    assert_eq!(left, outer, "the outer frame's context is the top again");
}

#[test]
fn objc_catch_clauses_match_by_class_and_hand_over_the_object() {
    cxx();
    let exception = guest_exception("Caught", "by class");
    let class_of = |name: &str| test_bridge().lock().unwrap().framework_class(&Translator, name).0;
    let memory = mem();
    let vtable = iphone_32bit::data_address("objc_ehtype_vtable").expect("objc_ehtype_vtable") + 8;
    let type_info = |name: &str, class: u32| {
        let at = alloc(12);
        for (i, word) in [vtable, cstring(name), class].iter().enumerate() {
            memory.write_u32(at + 4 * i as u32, *word);
        }
        at
    };
    // objc_exception_throw throws { object, type_info }.
    let record = alloc(16);
    for (i, word) in [exception, vtable, cstring("NSException"), memory.read_u32(exception)]
        .iter()
        .enumerate()
    {
        memory.write_u32(record + 4 * i as u32, *word);
    }
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    // libc++abi calls vtable slot 4 (can_catch) with catch_type, thrown_type, and adjusted pointer.
    let can_catch = memory.read_u32(vtable + 16);
    let mut check = |catch_type: u32, thrown_type: u32| {
        let adjusted = alloc(4);
        memory.write_u32(adjusted, record);
        let caught = runtime::call_guest(uc, can_catch, &[catch_type, thrown_type, adjusted]).unwrap() as u32 & 0xff;
        (caught, memory.read_u32(adjusted))
    };
    let thrown = record + 4;
    assert_eq!(
        check(iphone_32bit::data_address("OBJC_EHTYPE_id").unwrap(), thrown),
        (1, exception),
        "@catch (id e) gets the object"
    );
    assert_eq!(
        check(iphone_32bit::data_address("OBJC_EHTYPE_$_NSException").unwrap(), thrown).0,
        1
    );
    assert_eq!(
        check(type_info("NSObject", class_of("NSObject")), thrown).0,
        1,
        "a superclass's clause catches"
    );
    assert_eq!(
        check(type_info("NSString", class_of("NSString")), thrown).0,
        0,
        "another class's does not"
    );
    assert_eq!(
        check(type_info("NSException", 0), thrown).0,
        1,
        "a clause whose class is unknown matches by name"
    );
    assert_eq!(
        guest_export("__objc_personality_v0"),
        guest_export("__gxx_personality_sj0")
    );
    let cxx_thrown = guest_export("_ZTISt9exception");
    assert_eq!(
        check(iphone_32bit::data_address("OBJC_EHTYPE_id").unwrap(), cxx_thrown),
        (0, record)
    );
}

#[test]
fn dispatch_runs_guest_blocks_once_and_in_queue_order() {
    setup();
    let guest = Fake::new();
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&Default::default()).unwrap())));
    let stack_isa = guest.words(&[0; 5]);
    let malloc_isa = guest.words(&[0; 5]);
    bridge.lock().unwrap().set_special(stack_isa, Special::StackBlock);
    bridge.lock().unwrap().set_special(malloc_isa, Special::MallocBlock);
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame| dispatch_from_host(bridge, guest, frame).unwrap()));
    set_block_owner(guest);
    let context = Ctx { bridge, g: guest };
    let call_dispatch = |name: &str, words: &[u32]| {
        let word_at = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        call_function(&context, name, &word_at).unwrap() as u32
    };
    let runs: &'static Mutex<Vec<(u32, std::thread::ThreadId)>> = Box::leak(Box::new(Mutex::new(Vec::new())));
    guest.code(0x5001, move |words| {
        runs.lock()
            .unwrap()
            .push((guest.u32_at(words[0] + 20), std::thread::current().id()));
        0
    });
    let descriptor = guest.words(&[0, 24, guest.text("v4@?0")]);
    let block = |number: u32| guest.words(&[stack_isa, 1 << 30, 0, 0x5001, descriptor, number]);
    let numbers = || runs.lock().unwrap().iter().map(|entry| entry.0).collect::<Vec<_>>();

    // dispatch_once: Apple's 32-bit predicate is one word (the adjacent word stays untouched).
    let predicate = guest.words(&[0, 0x1234_5678]);
    call_dispatch("dispatch_once", &[predicate, block(1)]);
    call_dispatch("dispatch_once", &[predicate, block(2)]);
    assert_eq!(numbers(), [1]);
    assert_eq!(
        (guest.u32_at(predicate), guest.u32_at(predicate + 4)),
        (!0, 0x1234_5678)
    );

    // A serial queue runs async blocks in order on its worker thread; sync waits its turn.
    let queue = call_dispatch("dispatch_queue_create", &[guest.text("test"), 0]);
    assert_ne!(queue, 0);
    for number in 10..13 {
        call_dispatch("dispatch_async", &[queue, block(number)]);
    }
    call_dispatch("dispatch_sync", &[queue, block(13)]);
    assert_eq!(numbers(), [1, 10, 11, 12, 13]);
    let me = std::thread::current().id();
    assert!(
        runs.lock().unwrap()[1..4].iter().all(|entry| entry.1 != me),
        "async blocks ran on the queue's thread"
    );
    call_dispatch("dispatch_release", &[queue]);
    let global = call_dispatch("dispatch_get_global_queue", &[0, 0]);
    assert_ne!(global, 0);
    call_dispatch("dispatch_sync", &[global, block(20)]);
    assert_eq!(numbers().last(), Some(&20));
    let main = iphone_32bit::data_address("_dispatch_main_q").expect("_dispatch_main_q");
    assert_eq!(
        super::apple::handle_to_host(main),
        symbols::lookup("__dispatch_main_q").unwrap().0
    );
}

/// Verifies GIL-mode waiting threads release the guest lock so target threads can run guest code.
#[test]
#[ignore = "GIL mode: test-pc.sh runs it with ARM32_PARALLEL=0"]
fn gil_mode_waiting_threads_let_others_run_game_code() {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    fn callback(_uc: &mut Uc, _: &mut Args) -> Ret {
        CALLS.fetch_add(1, Ordering::SeqCst);
        Ret::Void
    }
    extern "C" fn game_code(_: Id, _: Sel, _: Id) {
        Translator.call(runtime::stub_for("test_gil_callback"), &[]).unwrap();
    }
    extern "C" fn serve(_: Id, _: Sel, from_game: Id) {
        let _gil = (from_game != 0).then(runtime::hold_gil);
        loop {
            run_loop::run_this_threads_loop_briefly();
        }
    }
    setup();
    assert!(!runtime::parallel(), "run with ARM32_PARALLEL=0 (test-pc.sh does)");
    iphone_32bit::register_function("test_gil_callback", callback);
    let class = define_class("GilModeTarget", "NSObject", 8);
    methods(class, &[("gameCode:", game_code as usize), ("serve:", serve as usize)]);
    let target = objc::send(objc::send(class, "alloc", &[]), "init", &[]);
    for (round, from_game) in [(1, 0), (2, 1)] {
        let thread_class = objc::class_named("NSThread");
        let worker = objc::send(
            objc::send(thread_class, "alloc", &[]),
            "initWithTarget:selector:object:",
            &[target, objc::sel("serve:"), from_game],
        );
        objc::send(worker, "start", &[]);
        let (finished, done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _gil = runtime::hold_gil();
            let selector = objc::sel("performSelector:onThread:withObject:waitUntilDone:");
            let perform: extern "C" fn(Id, Sel, Sel, Id, Id, u8) =
                unsafe { std::mem::transmute(objc::imp_for(target, selector).unwrap()) };
            perform(target, selector, objc::sel("gameCode:"), worker, 0, 1);
            let _ = finished.send(());
        });
        let serving = if from_game != 0 {
            "a run loop entered from game code"
        } else {
            "a thread's run loop"
        };
        done.recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| panic!("deadlock: waiting for {serving} kept the guest lock"));
        assert_eq!(CALLS.load(Ordering::SeqCst), round);
    }
}

/// Verifies variadic guest methods receive every register and stack word passed by the caller.
#[test]
fn game_methods_get_the_variable_arguments_their_caller_passed() {
    cxx();
    setup();
    // int sum(id self, SEL _cmd, int first, ...): first + r3 + two stack words.
    let code = alloc(16);
    for (i, half) in [0x9800u16, 0x9901, 0x4408, 0x4410, 0x4418, 0x4770].iter().enumerate() {
        // ldr r0, [sp]; ldr r1, [sp, #4]; add r0, r1; add r0, r2; add r0, r3; bx lr
        mem().write_bytes(code + i as u32 * 2, &half.to_le_bytes());
    }
    let (object, sum) = {
        let mut bridge = test_bridge().lock().unwrap();
        let host = objc::send(objc::send(objc::class_named("NSObject"), "alloc", &[]), "init", &[]);
        (
            bridge.guest_object(&Translator, host).unwrap(),
            bridge.guest_selector(&Translator, "g32VariadicSum:"),
        )
    };
    let class = call_stub("object_getClass", [object, 0, 0, 0], &[]).0;
    assert_eq!(
        call_stub("class_addMethod", [class, sum, code | 1, cstring("i12@0:4i8")], &[]).0,
        1
    );
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let send = runtime::stub_for("objc_msgSend");
    for round in 0..2 {
        let got = runtime::call_guest(uc, send, &[object, sum, 1, 20, 300, 4000]).unwrap() as u32;
        assert_eq!(got, 4321, "round {round}: r2, r3 and both stack words reach the method");
    }
}
