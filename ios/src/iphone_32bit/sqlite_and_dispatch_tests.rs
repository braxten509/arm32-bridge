//! Unit tests for 32-bit SQLite guest callbacks/destructors and Grand Central Dispatch groups/timers.
//!
//! Run by `cargo test` via `super::sqlite_and_dispatch_tests`. Uses `super::test_support`,
//! `super::objects`, and `arm32_bridge::{engine::runtime, iphone_32bit}`.
//!
//! Main parts, in order: SQLite round-trip with guest row and destructor callbacks, dispatch group
//! / `dispatch_after` / timer-source test, SQLite bind-text destructor contract test, and GIL-mode
//! SQLite callback lock-release test.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Ret, Uc};
use arm32_bridge::iphone_32bit;

use crate::apple::shared::test_gate::{open_when_blocking, Gate, HANG_LIMIT};

use super::objects::bridge::{dispatch_from_host, set_block_owner, Bridge, Special};
use super::objects::functions::{call_function, Ctx};
use super::objects::mirror;
use super::objects::testing::Fake;
use super::test_support::{alloc, call, cstring, setup};

#[test]
fn sqlite_round_trip_with_guest_callbacks() {
    static ROWS: Mutex<Vec<Vec<String>>> = Mutex::new(Vec::new());
    static FREED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    // exec's callback(argument, count, values, names): non-zero return aborts exec.
    fn row(_uc: &mut Uc, args: &mut Args) -> Ret {
        let (answer, count, values, names) = (args.u32(), args.u32(), args.u32(), args.u32());
        let text = |list: u32, i: u32| match mem().read_u32(list + 4 * i) {
            0 => "NULL".to_string(),
            pointer => mem().string(pointer),
        };
        ROWS.lock().unwrap().push(
            (0..count)
                .map(|i| format!("{}={}", text(names, i), text(values, i)))
                .collect(),
        );
        Ret::U32(answer)
    }
    fn destructor(_uc: &mut Uc, args: &mut Args) -> Ret {
        FREED.lock().unwrap().push(args.u32());
        Ret::Void
    }
    setup();
    iphone_32bit::register_function("test_sqlite_row", row);
    iphone_32bit::register_function("test_sqlite_destructor", destructor);
    let out = alloc(4);
    assert_eq!(call("sqlite3_open", [cstring(":memory:"), out, 0, 0], &[]).0, 0);
    let database = mem().read_u32(out);
    let error = alloc(4);
    let create = cstring("create table t(a integer, b real, c text); insert into t values(1, 2.5, 'one')");
    assert_eq!(call("sqlite3_exec", [database, create, 0, 0], &[error]).0, 0);
    // Error messages are guest heap strings freed via sqlite3_free.
    assert_eq!(
        call(
            "sqlite3_exec",
            [database, cstring("select a from nowhere"), 0, 0],
            &[error]
        )
        .0,
        1
    );
    let message = mem().read_u32(error);
    assert!(mem().string(message).contains("nowhere"), "{}", mem().string(message));
    call("sqlite3_free", [message, 0, 0, 0], &[]);

    // Bound values: packed double in r2:r3 and text with a guest destructor callback.
    let (statement, tail) = (alloc(4), alloc(4));
    let sql = cstring("insert into t values(?, ?, ?)");
    assert_eq!(
        call("sqlite3_prepare_v2", [database, sql, u32::MAX, statement], &[tail]).0,
        0
    );
    assert_eq!(mem().read_u32(tail), sql + 29, "the tail points into the game's text");
    let insert = mem().read_u32(statement);
    let quarter = 0.25f64.to_bits();
    assert_eq!(call("sqlite3_bind_int", [insert, 1, 7, 0], &[]).0, 0);
    assert_eq!(
        call(
            "sqlite3_bind_double",
            [insert, 2, quarter as u32, (quarter >> 32) as u32],
            &[]
        )
        .0,
        0
    );
    let seven = cstring("seven");
    assert_eq!(
        call(
            "sqlite3_bind_text",
            [insert, 3, seven, u32::MAX],
            &[runtime::stub_for("test_sqlite_destructor")]
        )
        .0,
        0
    );
    assert_eq!(call("sqlite3_step", [insert, 0, 0, 0], &[]).0, 101, "SQLITE_DONE");
    assert_eq!(call("sqlite3_finalize", [insert, 0, 0, 0], &[]).0, 0);
    assert_eq!(
        *FREED.lock().unwrap(),
        [seven],
        "the game's destructor gets its text back once SQLite is done"
    );

    // Row callback sees each row; a non-zero return stops iteration with SQLITE_ABORT (4).
    let select = cstring("select a, b, c from t order by a");
    let callback = runtime::stub_for("test_sqlite_row");
    assert_eq!(call("sqlite3_exec", [database, select, callback, 0], &[0]).0, 0);
    assert_eq!(
        *ROWS.lock().unwrap(),
        [vec!["a=1", "b=2.5", "c=one"], vec!["a=7", "b=0.25", "c=seven"]]
    );
    assert_eq!(call("sqlite3_exec", [database, select, callback, 1], &[0]).0, 4);
    assert_eq!(ROWS.lock().unwrap().len(), 3);

    // Column readers: column_text returns a stable guest pointer until the next step.
    assert_eq!(
        call("sqlite3_prepare_v2", [database, select, u32::MAX, statement], &[0]).0,
        0
    );
    let query = mem().read_u32(statement);
    assert_eq!(call("sqlite3_step", [query, 0, 0, 0], &[]).0, 100, "SQLITE_ROW");
    assert_eq!(call("sqlite3_column_int", [query, 0, 0, 0], &[]).0, 1);
    let (low, high) = call("sqlite3_column_double", [query, 1, 0, 0], &[]);
    assert_eq!(f64::from_bits(u64::from(low) | u64::from(high) << 32), 2.5);
    let text = call("sqlite3_column_text", [query, 2, 0, 0], &[]).0;
    assert_eq!(mem().string(text), "one");
    assert_eq!(call("sqlite3_column_text", [query, 2, 0, 0], &[]).0, text);
    assert_eq!(call("sqlite3_step", [query, 0, 0, 0], &[]).0, 100);
    assert_eq!(
        mem().string(call("sqlite3_column_text", [query, 2, 0, 0], &[]).0),
        "seven"
    );
    assert_eq!(call("sqlite3_step", [query, 0, 0, 0], &[]).0, 101);
    assert_eq!(call("sqlite3_reset", [query, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("sqlite3_finalize", [query, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("sqlite3_close", [database, 0, 0, 0], &[]).0, 0);
}

#[test]
fn dispatch_groups_timers_and_after_run_guest_blocks() {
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
        call_function(&context, name, &word_at).unwrap()
    };
    let runs: &'static Mutex<Vec<u32>> = Box::leak(Box::new(Mutex::new(Vec::new())));
    let ran: &'static Gate = Box::leak(Box::default());
    guest.code(0x5101, move |words| {
        runs.lock().unwrap().push(guest.u32_at(words[0] + 20));
        ran.open();
        0
    });
    let descriptor = guest.words(&[0, 24, guest.text("v4@?0")]);
    let block = |number: u32| guest.words(&[stack_isa, 1 << 30, 0, 0x5101, descriptor, number]);
    let count = |number: u32| runs.lock().unwrap().iter().filter(|&&entry| entry == number).count();
    let split = |time: u64| [time as u32, (time >> 32) as u32];

    // Dispatch groups: wait(DISPATCH_TIME_FOREVER) observes all async tasks complete.
    let group = call_dispatch("dispatch_group_create", &[]) as u32;
    let global = call_dispatch("dispatch_get_global_queue", &[0, 0]) as u32;
    for number in 1..=3 {
        call_dispatch("dispatch_group_async", &[group, global, block(number)]);
    }
    assert_eq!(call_dispatch("dispatch_group_wait", &[group, !0, !0]), 0);
    assert_eq!((count(1), count(2), count(3)), (1, 1, 1));
    // Entered and not left: immediate wait times out; notify fires after leave.
    call_dispatch("dispatch_group_enter", &[group]);
    assert_ne!(call_dispatch("dispatch_group_wait", &[group, 0, 0]) as u32, 0);
    let queue = call_dispatch("dispatch_queue_create", &[guest.text("timers"), 0]) as u32;
    call_dispatch("dispatch_group_notify", &[group, queue, block(4)]);
    // Returns once everything sent to the queue before it has run.
    let drain = || {
        call_dispatch("dispatch_sync", &[queue, block(0)]);
    };
    drain();
    assert_eq!(count(4), 0, "the group isn't empty yet");
    call_dispatch("dispatch_group_leave", &[group]);
    drain();
    assert_eq!(count(4), 1, "notify ran once the group emptied");

    // dispatch_after: an hour ahead the block is held back; a time that has come runs it.
    let after = |delta: u64, number: u32| {
        let [delta_low, delta_high] = split(delta);
        let [low, high] = split(call_dispatch("dispatch_time", &[0, 0, delta_low, delta_high]));
        call_dispatch("dispatch_after", &[low, high, queue, block(number)]);
    };
    after(3_600_000_000_000, 7);
    after(0, 5);
    drain();
    assert_eq!(count(5), 1, "dispatch_after ran its block");
    assert_eq!(count(7), 0, "dispatch_after ran its block early");

    // Timer source: starts suspended, fires repeatedly after resume, and stops when suspended.
    let kind = iphone_32bit::data_address("_dispatch_source_type_timer").expect("_dispatch_source_type_timer");
    let source = call_dispatch("dispatch_source_create", &[kind, 0, 0, queue]) as u32;
    assert_ne!(source, 0);
    call_dispatch("dispatch_source_set_event_handler", &[source, block(6)]);
    let [start_low, start_high] = split(call_dispatch("dispatch_time", &[0, 0, 0, 0]));
    // Every nanosecond: it is due again whenever its thread looks.
    call_dispatch(
        "dispatch_source_set_timer",
        &[source, start_low, start_high, 1, 0, 0, 0],
    );
    drain();
    assert_eq!(count(6), 0, "a new source is suspended");
    call_dispatch("dispatch_resume", &[source]);
    ran.wait_until(|| count(6) >= 2);
    call_dispatch("dispatch_suspend", &[source]);
    // A handler already sent finds the source suspended; after it nothing more is sent.
    drain();
    let fired = count(6);
    drain();
    drain();
    assert_eq!(count(6), fired, "suspended, it stops");
}

#[test]
fn sqlite_bind_text_destructors_follow_sqlites_contract() {
    static FREED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    fn destructor(_uc: &mut Uc, args: &mut Args) -> Ret {
        FREED.lock().unwrap().push(args.u32());
        Ret::Void
    }
    let freed = || FREED.lock().unwrap().clone();
    setup();
    iphone_32bit::register_function("test_sqlite_contract_destructor", destructor);
    let game_destructor = runtime::stub_for("test_sqlite_contract_destructor");
    let out = alloc(4);
    assert_eq!(call("sqlite3_open", [cstring(":memory:"), out, 0, 0], &[]).0, 0);
    let database = mem().read_u32(out);
    assert_eq!(
        call(
            "sqlite3_exec",
            [database, cstring("create table t(x text)"), 0, 0],
            &[0]
        )
        .0,
        0
    );
    assert_eq!(
        call(
            "sqlite3_prepare_v2",
            [database, cstring("insert into t values(?)"), u32::MAX, out],
            &[0]
        )
        .0,
        0
    );
    let insert = mem().read_u32(out);
    let (first, second, third) = (cstring("first"), cstring("second"), cstring("third"));
    assert_eq!(
        call("sqlite3_bind_text", [insert, 1, first, u32::MAX], &[game_destructor]).0,
        0
    );
    assert_eq!(freed(), Vec::<u32>::new(), "not while SQLite still uses it");
    // Rebinding releases the previous string.
    assert_eq!(
        call("sqlite3_bind_text", [insert, 1, second, u32::MAX], &[u32::MAX]).0,
        0,
        "SQLITE_TRANSIENT"
    );
    assert_eq!(freed(), [first]);
    // Failed bind (SQLITE_RANGE 25) still invokes the destructor; NULL text never does.
    assert_eq!(
        call("sqlite3_bind_text", [insert, 9, third, 5], &[game_destructor]).0,
        25
    );
    assert_eq!(freed(), [first, third]);
    assert_eq!(
        call("sqlite3_bind_text", [insert, 1, 0, u32::MAX], &[game_destructor]).0,
        0
    );
    assert_eq!(freed(), [first, third]);
    // SQLITE_STATIC (0) never invokes a destructor.
    let fourth = cstring("fourth");
    assert_eq!(call("sqlite3_bind_text", [insert, 1, fourth, 6], &[0]).0, 0);
    assert_eq!(call("sqlite3_step", [insert, 0, 0, 0], &[]).0, 101);
    let last = cstring("last");
    assert_eq!(call("sqlite3_reset", [insert, 0, 0, 0], &[]).0, 0);
    assert_eq!(
        call("sqlite3_bind_text", [insert, 1, last, u32::MAX], &[game_destructor]).0,
        0
    );
    assert_eq!(call("sqlite3_step", [insert, 0, 0, 0], &[]).0, 101);
    assert_eq!(freed(), [first, third]);
    assert_eq!(call("sqlite3_finalize", [insert, 0, 0, 0], &[]).0, 0);
    assert_eq!(
        freed(),
        [first, third, last],
        "finalizing is when SQLite is done with the last one"
    );
    assert_eq!(call("sqlite3_close", [database, 0, 0, 0], &[]).0, 0);
}

/// Verifies GIL-mode SQLite callbacks release the guest lock without deadlocking another thread.
#[test]
#[ignore = "GIL mode: test-pc.sh runs it with ARM32_PARALLEL=0"]
fn gil_mode_sqlite_callbacks_let_other_threads_wait_for_the_connection() {
    static DATABASE: AtomicU32 = AtomicU32::new(0);
    static OTHER: Mutex<Option<std::sync::mpsc::Receiver<u32>>> = Mutex::new(None);
    fn row(_uc: &mut Uc, _args: &mut Args) -> Ret {
        let entering = Arc::new(Gate::new());
        let (finished, result) = std::sync::mpsc::channel();
        *OTHER.lock().unwrap() = Some(result);
        let blocking = entering.clone();
        std::thread::spawn(move || {
            let _gil = runtime::hold_gil();
            let out = alloc(4);
            let sql = cstring("select 2");
            open_when_blocking(&blocking);
            let answer = call(
                "sqlite3_prepare_v2",
                [DATABASE.load(Ordering::SeqCst), sql, u32::MAX, out],
                &[0],
            )
            .0;
            finished.send(answer).unwrap();
        });
        // Until the other thread is about to wait for the connection, without the guest lock.
        runtime::without_gil(|| entering.wait());
        Ret::U32(0)
    }
    setup();
    assert!(!runtime::parallel(), "run with ARM32_PARALLEL=0 (test-pc.sh does)");
    iphone_32bit::register_function("test_sqlite_row_letting_go", row);
    let out = alloc(4);
    assert_eq!(call("sqlite3_open", [cstring(":memory:"), out, 0, 0], &[]).0, 0);
    DATABASE.store(mem().read_u32(out), Ordering::SeqCst);
    let (sql, callback) = (cstring("select 1"), runtime::stub_for("test_sqlite_row_letting_go"));
    let (done, exec) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let answer = call(
            "sqlite3_exec",
            [DATABASE.load(Ordering::SeqCst), sql, callback, 0],
            &[0],
        )
        .0;
        done.send(answer).unwrap();
    });
    assert_eq!(
        exec.recv_timeout(HANG_LIMIT),
        Ok(0),
        "deadlock: the callback couldn't get the guest lock back"
    );
    let other = OTHER.lock().unwrap().take().expect("the callback ran");
    assert_eq!(
        other.recv_timeout(HANG_LIMIT),
        Ok(0),
        "the other thread's prepare went through after exec"
    );
}
