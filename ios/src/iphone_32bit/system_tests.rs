//! Unit tests for Darwin 32-bit signals, regex, Mach VM, thread stacks, backtrace, and send lanes.
//!
//! Run by `cargo test` via `super::system_tests`. Uses `super::test_support`,
//! `arm32_bridge::{engine::{memory, runtime}, iphone_32bit, translator::send_cache}`, and the
//! handlers registered by `super::{mach, regex, signals, system}`.
//!
//! Main parts, in order: signal delivery/masking tests, regex flag/layout test, Mach VM and stack
//! tests, backtrace test, re-raised signal test, register-parking test, send-lane test, and
//! fixed-address `vm_allocate` test.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::memory;
use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, GuestCpu, Ret, Uc};
use arm32_bridge::iphone_32bit;
use arm32_bridge::translator::send_cache;

use super::test_support::{alloc, call, cstring, errno, setup, three_words, words};
use crate::apple::shared::test_gate::HANG_LIMIT;

#[own_test]
fn signals_use_darwins_numbers_and_layouts() {
    // Records (signal, si_signo) for each handler invocation.
    static RUNS: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
    fn handler(_uc: &mut Uc, args: &mut Args) -> Ret {
        let (signal, info) = (args.u32(), args.u32());
        RUNS.lock()
            .unwrap()
            .push((signal, if info == 0 { 0 } else { mem().read_u32(info) }));
        Ret::Void
    }
    setup();
    iphone_32bit::register_function("test_darwin_signal_handler", handler);
    let handler = runtime::stub_for("test_darwin_signal_handler");
    const SIGUSR1: u32 = 30; // Linux: 10
    const SA_SIGINFO: u32 = 0x40; // Linux: 4
                                  // struct sigaction { handler, mask, flags }
    assert_eq!(
        call("sigaction", [SIGUSR1, words(&[handler, 1 << 1, SA_SIGINFO]), 0, 0], &[]).0,
        0
    );
    let old = alloc(12);
    assert_eq!(call("sigaction", [SIGUSR1, 0, old, 0], &[]).0, 0);
    assert_eq!(three_words(old), (handler, 2, SA_SIGINFO));
    assert_eq!(call("raise", [SIGUSR1, 0, 0, 0], &[]).0, 0);
    assert_eq!(
        *RUNS.lock().unwrap(),
        [(30, 30)],
        "run before raise returns, with Darwin's number"
    );
    // Blocked (SIG_BLOCK 1; bit n-1 = signal n), delivered on SIG_UNBLOCK (2).
    let set = words(&[1 << (SIGUSR1 - 1)]);
    assert_eq!(call("sigprocmask", [1, set, 0, 0], &[]).0, 0);
    assert_eq!(call("raise", [SIGUSR1, 0, 0, 0], &[]).0, 0);
    assert_eq!(RUNS.lock().unwrap().len(), 1, "blocked");
    let was = alloc(4);
    assert_eq!(call("sigprocmask", [2, set, was, 0], &[]).0, 0);
    assert_eq!(mem().read_u32(was), 1 << 29);
    assert_eq!(RUNS.lock().unwrap().len(), 2, "unblocking runs the waiting signal");
    // signal(SIGPIPE 13, SIG_IGN) returns the previous handler; an ignored raise is a no-op.
    assert_eq!(call("signal", [13, 1, 0, 0], &[]).0, 0);
    assert_eq!(call("raise", [13, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("signal", [13, 0, 0, 0], &[]).0, 1);
    // Crash-reporter SIGSEGV registrations succeed while real faults remain with the bridge.
    assert_eq!(
        call("sigaction", [11, words(&[handler, 0, SA_SIGINFO]), 0, 0], &[]).0,
        0
    );
    assert_eq!(
        mem().string(call("strsignal", [10, 0, 0, 0], &[]).0),
        "Bus error",
        "Darwin's 10 (Linux: SIGUSR1)"
    );
    // sigaltstack: stack_t { sp, size, flags }; starts disabled (SS_DISABLE 4).
    let (first, second, stack) = (alloc(12), alloc(12), alloc(65536));
    assert_eq!(call("sigaltstack", [words(&[stack, 65536, 0]), first, 0, 0], &[]).0, 0);
    assert_eq!(mem().read_u32(first + 8), 4);
    assert_eq!(call("sigaltstack", [0, second, 0, 0], &[]).0, 0);
    assert_eq!(three_words(second), (stack, 65536, 0));
}

#[own_test]
fn regex_uses_darwins_flags_and_match_layout() {
    const REG_EXTENDED: u32 = 1;
    const REG_ICASE: u32 = 2;
    const REG_NOSUB: u32 = 4; // glibc: REG_NEWLINE
    const REG_NEWLINE: u32 = 8; // glibc: REG_NOSUB
                                // regex_t { re_magic, re_nsub, re_endp, re_g }; regmatch_t { off_t so, eo } (16 bytes).
    let regex = alloc(16);
    assert_eq!(
        call("regcomp", [regex, cstring("([a-z]+)-([0-9]+)"), REG_EXTENDED, 0], &[]).0,
        0
    );
    assert_eq!(mem().read_u32(regex + 4), 2, "re_nsub");
    let matches = alloc(48);
    assert_eq!(call("regexec", [regex, cstring("xx abc-42 yy"), 3, matches], &[0]).0, 0);
    let pairs: Vec<(u64, u64)> = (0..3)
        .map(|i| (mem().read_u64(matches + 16 * i), mem().read_u64(matches + 16 * i + 8)))
        .collect();
    assert_eq!(pairs, [(3, 9), (3, 6), (7, 9)]);
    assert_eq!(
        call("regexec", [regex, cstring("nothing"), 0, 0], &[0]).0,
        1,
        "REG_NOMATCH"
    );
    call("regfree", [regex, 0, 0, 0], &[]);
    // Darwin REG_NEWLINE: ^ matches after a line break.
    assert_eq!(
        call(
            "regcomp",
            [regex, cstring("^B"), REG_EXTENDED | REG_ICASE | REG_NEWLINE, 0],
            &[]
        )
        .0,
        0
    );
    assert_eq!(call("regexec", [regex, cstring("a\nb"), 0, 0], &[0]).0, 0);
    call("regfree", [regex, 0, 0, 0], &[]);
    // Darwin REG_NOSUB: regexec leaves the matches buffer untouched.
    assert_eq!(call("regcomp", [regex, cstring("b"), REG_NOSUB, 0], &[]).0, 0);
    mem().write_bytes(matches, &[0xEE; 16]);
    assert_eq!(call("regexec", [regex, cstring("abc"), 1, matches], &[0]).0, 0);
    assert_eq!(mem().bytes(matches, 16), [0xEE; 16]);
    call("regfree", [regex, 0, 0, 0], &[]);
    assert_eq!(
        call("regcomp", [regex, cstring("(a"), REG_EXTENDED, 0], &[]).0,
        8,
        "REG_EPAREN"
    );
}

#[own_test]
fn mach_memory_calls_work_on_guest_memory() {
    const TASK: u32 = 0x103;
    let address = alloc(4);
    assert_eq!(
        call("vm_allocate", [TASK, address, 8192, 1], &[]).0,
        0,
        "VM_FLAGS_ANYWHERE"
    );
    let block = mem().read_u32(address);
    assert_eq!(block % 4096, 0);
    assert!(mem().bytes(block, 8192).iter().all(|&byte| byte == 0));
    mem().write_bytes(block + 100, b"crash report");
    let (copy, copied) = (alloc(16), alloc(4));
    assert_eq!(call("vm_read_overwrite", [TASK, block + 100, 12, copy], &[copied]).0, 0);
    assert_eq!(
        (mem().bytes(copy, 12), mem().read_u32(copied)),
        (&b"crash report"[..], 12)
    );
    // Unmapped memory yields KERN_INVALID_ADDRESS (1) instead of faulting.
    assert_eq!(call("vm_read_overwrite", [TASK, 0x10, 12, copy], &[copied]).0, 1);
    assert_eq!(call("vm_protect", [TASK, block, 8192, 0], &[3]).0, 0);
    assert_eq!(call("vm_deallocate", [TASK, block, 8192, 0], &[]).0, 0);
    // Apple reports the stack top (highest address) and total stack size.
    let thread = call("pthread_self", [0; 4], &[]).0;
    let top = call("pthread_get_stackaddr_np", [thread, 0, 0, 0], &[]).0;
    let size = call("pthread_get_stacksize_np", [thread, 0, 0, 0], &[]).0;
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    assert_eq!(top, uc.get_data().stack_top);
    assert!(
        [runtime::MAIN_STACK_SIZE, runtime::THREAD_STACK_SIZE].contains(&size),
        "{size:#x}"
    );
}

/// Checks that a blocked host call can be suspended twice and keeps the original ARM state.
#[own_test]
fn mach_suspends_blocked_guest_with_nested_counts() {
    use std::sync::mpsc;

    const MARKER: u32 = 0x1234_9876;
    static READY: Mutex<Option<mpsc::Sender<u32>>> = Mutex::new(None);
    static RELEASE: Mutex<Option<mpsc::Receiver<()>>> = Mutex::new(None);

    fn block(_uc: &mut Uc, args: &mut Args) -> Ret {
        let marker = args.u32();
        let port = arm32_bridge::android::system_calls::threads::current_handle();
        let ready = READY.lock().unwrap().take().unwrap();
        let release = RELEASE.lock().unwrap().take().unwrap();
        runtime::without_gil(|| {
            ready.send(port).unwrap();
            release.recv_timeout(HANG_LIMIT).unwrap();
        });
        Ret::U32(marker)
    }

    setup();
    iphone_32bit::register_function("test_mach_block", block);
    let entry = runtime::stub_for("test_mach_block");
    let (ready, waiting) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    *READY.lock().unwrap() = Some(ready);
    *RELEASE.lock().unwrap() = Some(gate);
    let worker = std::thread::spawn(move || {
        let _gil = runtime::hold_gil();
        runtime::call_guest(runtime::engine(), entry, &[MARKER]).unwrap()
    });
    let port = waiting.recv_timeout(HANG_LIMIT).unwrap();
    let state = alloc(17 * 4);
    let count = words(&[17]);
    let port_array = alloc(4);
    let port_count = alloc(4);
    assert_eq!(call("task_threads", [0x103, port_array, port_count, 0], &[]).0, 0);
    let ports = mem().read_u32(port_array);
    assert!((0..mem().read_u32(port_count)).any(|index| mem().read_u32(ports + index * 4) == port));
    assert_eq!(call("pthread_mach_thread_np", [port, 0, 0, 0], &[]).0, port);
    assert_eq!(call("thread_suspend", [port, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("thread_suspend", [port, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("thread_get_state", [port, 1, state, count], &[]).0, 0);
    assert_eq!(mem().read_u32(state), MARKER);
    let before = mem().bytes(state, 17 * 4).to_vec();
    assert_eq!(call("thread_resume", [port, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("thread_get_state", [port, 1, state, count], &[]).0, 0);
    assert_eq!(mem().bytes(state, 17 * 4), before);
    assert_eq!(call("thread_resume", [port, 0, 0, 0], &[]).0, 0);
    release.send(()).unwrap();
    assert_eq!(worker.join().unwrap() as u32, MARKER);
    assert_eq!(
        call("vm_deallocate", [0x103, ports, mem().read_u32(port_count) * 4, 0], &[]).0,
        0
    );
}

/// Checks that a worker spinning in guest code reaches a safe point with its own ARM state.
#[own_test]
fn mach_suspends_running_guest() {
    setup();
    let gate = words(&[0, 0]);
    let mut pipe = [0i32; 2];
    assert_eq!(unsafe { libc::pipe(pipe.as_mut_ptr()) }, 0);
    // push {r4,lr}; mov r4, r0; mov r0, r1; add r1, r4, #4; mov r2, #1; str r2, [r4, #4];
    // mov r12, #4; svc #0x80 (write one byte); ldr r2, [r4]; cmp r2, #0; beq ldr; pop {r4,pc}
    let entry = words(&[
        0xE92D_4010,
        0xE1A0_4000,
        0xE1A0_0001,
        0xE284_1004,
        0xE3A0_2001,
        0xE584_2004,
        0xE3A0_C004,
        0xEF00_0080,
        0xE594_2000,
        0xE352_0000,
        0x0AFF_FFFC,
        0xE8BD_8010,
    ]);
    let (ready, waiting) = std::sync::mpsc::channel();
    let write_end = pipe[1] as u32;
    let worker = std::thread::spawn(move || {
        let _gil = runtime::hold_gil();
        let uc = runtime::engine();
        ready
            .send(arm32_bridge::android::system_calls::threads::current_handle())
            .unwrap();
        runtime::call_guest(uc, entry, &[gate, write_end]).unwrap();
    });
    let stop = unsafe { &*mem().host(gate).cast::<AtomicU32>() };
    let port = waiting.recv_timeout(HANG_LIMIT).unwrap();
    // The guest's write wakes this read just before its loop starts.
    let mut readable = libc::pollfd {
        fd: pipe[0],
        events: libc::POLLIN,
        revents: 0,
    };
    let limit = HANG_LIMIT.as_millis() as i32;
    if unsafe { libc::poll(&mut readable, 1, limit) } != 1 {
        stop.store(1, Ordering::Release);
        panic!("hung: the guest did not reach its loop");
    }
    let state = alloc(17 * 4);
    let count = words(&[17]);
    let suspended = call("thread_suspend", [port, 0, 0, 0], &[]).0;
    let status = call("thread_get_state", [port, 1, state, count], &[]).0;
    let address = mem().read_u32(state + 15 * 4);
    let argument = mem().read_u32(state + 4 * 4);
    stop.store(1, Ordering::Release);
    let resumed = call("thread_resume", [port, 0, 0, 0], &[]).0;
    worker.join().unwrap();
    assert_eq!((suspended, status, resumed), (0, 0, 0));
    assert_eq!(argument, gate);
    // At the write or in the loop after it.
    assert!((entry + 28..entry + 48).contains(&address), "{:#x}", address - entry);
    for descriptor in pipe {
        unsafe { libc::close(descriptor) };
    }
}

/// Verifies host threads (dispatch workers, timers) return their guest stack when they exit.
#[own_test]
fn host_threads_give_their_guest_stack_back_when_they_end() {
    setup();
    let room = (memory::STACK_TOP - memory::STACK_BASE) / runtime::THREAD_STACK_SIZE;
    for _ in 0..room + 8 {
        std::thread::spawn(|| {
            let _gil = runtime::hold_gil();
            runtime::engine();
        })
        .join()
        .expect("the thread got a guest stack");
    }
}

#[own_test]
fn backtrace_follows_apples_frame_chain() {
    // Apple armv7 frames: r7 points at { saved_r7, return_address }, callers higher on stack.
    let frames = alloc(16);
    for (i, word) in [frames + 8, 0x3001, 0, 0x2001].iter().enumerate() {
        mem().write_u32(frames + i as u32 * 4, *word);
    }
    let buffer = alloc(16);
    let handler = iphone_32bit::function("backtrace").expect("backtrace is registered");
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let (saved_frame_pointer, saved_link_register) = (uc.reg(7), uc.reg(14));
    uc.set_reg(7, frames);
    uc.set_reg(14, 0x4001);
    let result = handler(uc, &mut Args::new([buffer, 4, 0, 0], 0));
    uc.set_reg(7, saved_frame_pointer);
    uc.set_reg(14, saved_link_register);
    assert!(matches!(result, Ret::U32(3)));
    assert_eq!(
        [0, 1, 2].map(|i| mem().read_u32(buffer + 4 * i)),
        [0x4001, 0x3001, 0x2001]
    );
}

#[own_test]
fn signal_raised_in_its_own_handler_runs_when_handler_returns() {
    static RUNS: AtomicU32 = AtomicU32::new(0);
    static DURING: AtomicU32 = AtomicU32::new(0);
    fn handler(uc: &mut Uc, args: &mut Args) -> Ret {
        let signal = args.u32();
        if RUNS.fetch_add(1, Ordering::SeqCst) == 0 {
            // Without SA_NODEFER, the signal is masked during its handler and delivered on return.
            let raise = iphone_32bit::function("raise").unwrap();
            raise(uc, &mut Args::new([signal, 0, 0, 0], 0));
            DURING.store(RUNS.load(Ordering::SeqCst), Ordering::SeqCst);
        }
        Ret::Void
    }
    setup();
    iphone_32bit::register_function("test_reraising_signal_handler", handler);
    const SIGUSR2: u32 = 31;
    let action = words(&[runtime::stub_for("test_reraising_signal_handler"), 0, 0]);
    assert_eq!(call("sigaction", [SIGUSR2, action, 0, 0], &[]).0, 0);
    assert_eq!(call("raise", [SIGUSR2, 0, 0, 0], &[]).0, 0);
    assert_eq!(DURING.load(Ordering::SeqCst), 1, "not run inside its own handler");
    assert_eq!(
        RUNS.load(Ordering::SeqCst),
        2,
        "run as soon as the first handler returned"
    );
}

#[own_test]
fn phone_function_parks_its_callers_registers() {
    // Signal delivery for a thread parked inside a host function reads its parked registers.
    static PARKED: Mutex<Option<[u32; 16]>> = Mutex::new(None);
    fn handler(uc: &mut Uc, _: &mut Args) -> Ret {
        let parked = std::array::from_fn(|i| uc.get_data().runner.parked[i].load(Ordering::Relaxed));
        *PARKED.lock().unwrap() = Some(parked);
        Ret::Void
    }
    setup();
    if !runtime::parallel() {
        return; // single-threaded mode does not park registers
    }
    iphone_32bit::register_function("test_parking_function", handler);
    let index = (runtime::stub_for("test_parking_function") - memory::stub_base()) / 8;
    let value = |i: usize| 0x1000 + i as u32 * 0x11;
    let parked = {
        let _gil = runtime::hold_gil();
        let uc = runtime::engine();
        let saved: Vec<u32> = (0..15).map(|i| uc.reg(i)).collect();
        (0..15).for_each(|i| uc.set_reg(i, value(i)));
        runtime::call_stub(uc, index);
        saved
            .iter()
            .enumerate()
            .for_each(|(i, register)| uc.set_reg(i, *register));
        PARKED.lock().unwrap().take().expect("the function ran")
    };
    let wanted: [u32; 16] = std::array::from_fn(|i| value(i.min(14)));
    assert_eq!(parked, wanted);
}

#[own_test]
fn send_lane_jumps_straight_to_remembered_method() {
    // Remembered (class, selector) pairs bypass the host objc_msgSend stub directly into guest code.
    static CALLS: AtomicU32 = AtomicU32::new(0);
    fn handler(_: &mut Uc, _: &mut Args) -> Ret {
        CALLS.fetch_add(1, Ordering::SeqCst);
        Ret::U32(1000)
    }
    setup();
    iphone_32bit::register_function("test_send_lane", handler);
    let stub = runtime::stub_for("test_send_lane");
    let cache = runtime::send_cache("test_send_lane");
    // Method: adds r0, r2, #1; bx lr (Thumb).
    let method = alloc(4);
    for (i, half) in [0x1C50u16, 0x4770].iter().enumerate() {
        mem().write_bytes(method + i as u32 * 2, &half.to_le_bytes());
    }
    // Caller: push {r4, lr}; blx r3; pop {r4, pc} (ARM).
    let caller = alloc(12);
    for (i, word) in [0xE92D_4010u32, 0xE12F_FF33, 0xE8BD_8010].iter().enumerate() {
        mem().write_u32(caller + i as u32 * 4, *word);
    }
    let (class, receiver) = (alloc(16), alloc(16));
    mem().write_u32(receiver, class);
    let selector = cstring("testLaneSelector");
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    // Calls `target` with a message send's arguments.
    let mut call = |target: u32, receiver: u32, selector: u32| {
        runtime::call_guest(uc, caller, &[receiver, selector, 5, target]).unwrap() as u32
    };
    // Colliding selector in the same cache slot.
    let other = selector + (4 << send_cache::BITS);
    let calls = || CALLS.load(Ordering::SeqCst);
    assert_eq!(call(stub, receiver, selector), 1000, "not remembered yet");
    cache.put(class, selector, method | 1);
    // The lane just made goes live with the next batch of translated blocks: run more
    // new code (`bx lr`, Thumb) than a batch holds, so nothing waits for the batch's age.
    let fresh = alloc(64 * 4);
    for block in (0..64).map(|index| fresh + index * 4) {
        mem().write_bytes(block, &0x4770u16.to_le_bytes());
        call(block | 1, receiver, selector);
    }
    let before = calls();
    assert_eq!(
        call(stub, receiver, selector),
        6,
        "straight to the method, r2 as the caller left it"
    );
    assert_eq!(calls(), before, "the function was not called");
    assert_eq!(call(stub, 0, selector), 1000, "a nil receiver goes to the function");
    assert_eq!(
        call(stub, receiver, other),
        1000,
        "another selector goes to the function"
    );
    cache.clear();
    assert_eq!(call(stub, receiver, selector), 1000, "forgotten");
}

#[own_test]
fn vm_allocate_at_taken_address_answers_no_space() {
    const TASK: u32 = 0x103;
    let address = alloc(4);
    assert_eq!(call("vm_allocate", [TASK, address, 8192, 1], &[]).0, 0);
    let block = mem().read_u32(address);
    mem().write_bytes(block + 16, b"still here");
    // VM_FLAGS_FIXED (0) over an existing allocation returns KERN_NO_SPACE (3) untouched.
    mem().write_u32(address, block);
    assert_eq!(call("vm_allocate", [TASK, address, 4096, 0], &[]).0, 3);
    assert_eq!(mem().bytes(block + 16, 10), b"still here");
    assert_eq!(mem().read_u32(address), block, "the address is left as it was");
    // Also refuses overlapping the program's malloc heap.
    let heap_block = alloc(4096);
    mem().write_u32(heap_block, 0x1234_5678);
    mem().write_u32(address, heap_block & !0xFFF);
    assert_eq!(call("vm_allocate", [TASK, address, 4096, 0], &[]).0, 3);
    assert_eq!(mem().read_u32(heap_block), 0x1234_5678);
    call("vm_deallocate", [TASK, block, 8192, 0], &[]);
}

#[own_test]
fn darwin_mmap_mprotect_munmap_and_alarm_work() {
    const PROT_READ_WRITE: u32 = 3;
    const PROT_READ: u32 = 1;
    const DARWIN_MAP_PRIVATE_ANON: u32 = 0x1002;
    const VM_TAG_DESCRIPTOR: u32 = 0x4D00_0000;
    let mapped = call(
        "mmap",
        [0, 4096, PROT_READ_WRITE, DARWIN_MAP_PRIVATE_ANON],
        &[VM_TAG_DESCRIPTOR, 0, 0],
    )
    .0;
    assert_ne!(
        mapped,
        u32::MAX,
        "anonymous Darwin mmap must succeed even with a VM tag fd"
    );
    mem().write_bytes(mapped, b"mapped");
    assert_eq!(mem().bytes(mapped, 6), b"mapped");
    assert_eq!(call("mprotect", [mapped, 4096, PROT_READ, 0], &[]).0, 0);
    assert_eq!(call("munmap", [mapped, 4096, 0, 0], &[]).0, 0);
    assert_eq!(call("alarm", [0, 0, 0, 0], &[]).0, 0);
}

#[own_test]
fn is_guest32_program_matches_header_even_when_body_is_truncated() {
    let mut thin_arm32 = Vec::new();
    thin_arm32.extend_from_slice(&0xFEED_FACEu32.to_le_bytes());
    thin_arm32.extend_from_slice(&12u32.to_le_bytes());
    thin_arm32.extend_from_slice(&9u32.to_le_bytes());
    assert!(super::is_guest32_program(&thin_arm32));

    let mut thin_arm64 = Vec::new();
    thin_arm64.extend_from_slice(&0xFEED_FACFu32.to_le_bytes());
    thin_arm64.extend_from_slice(&0x0100_000Cu32.to_le_bytes());
    thin_arm64.extend_from_slice(&0u32.to_le_bytes());
    assert!(!super::is_guest32_program(&thin_arm64));

    assert!(!super::is_guest32_program(b"not a macho header"));
}

#[own_test]
fn darwin_named_semaphores_cancel_type_localeconv_and_wide_strings_work() {
    const DARWIN_OPEN_CREATE: u32 = 0x0200;
    const DARWIN_OPEN_EXCLUSIVE: u32 = 0x0800;
    const DARWIN_ENOENT: u32 = 2;
    const DARWIN_EEXIST: u32 = 17;
    const DARWIN_EINVAL: u32 = 22;
    const DARWIN_EAGAIN: u32 = 35;
    const PTHREAD_CANCEL_ASYNCHRONOUS: u32 = 0;
    const PTHREAD_CANCEL_DEFERRED: u32 = 2;

    setup();
    let name = cstring("/gamebridge_test_sem");
    assert_eq!(call("sem_open", [name, 0, 0, 0], &[]).0, u32::MAX);
    assert_eq!(errno(), DARWIN_ENOENT);

    let semaphore = call("sem_open", [name, DARWIN_OPEN_CREATE, 0o600, 1], &[]).0;
    assert_ne!(semaphore, u32::MAX);
    assert_eq!(
        call(
            "sem_open",
            [name, DARWIN_OPEN_CREATE | DARWIN_OPEN_EXCLUSIVE, 0o600, 1],
            &[]
        )
        .0,
        u32::MAX
    );
    assert_eq!(errno(), DARWIN_EEXIST);
    let reopened = call("sem_open", [name, 0, 0, 0], &[]).0;
    assert_eq!(reopened, semaphore);

    assert_eq!(call("sem_trywait", [semaphore, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("sem_trywait", [semaphore, 0, 0, 0], &[]).0, u32::MAX);
    assert_eq!(errno(), DARWIN_EAGAIN);
    assert_eq!(call("sem_post", [semaphore, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("sem_wait", [semaphore, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("sem_unlink", [name, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("sem_close", [reopened, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("sem_close", [semaphore, 0, 0, 0], &[]).0, 0);

    let previous_type = alloc(4);
    assert_eq!(
        call(
            "pthread_setcanceltype",
            [PTHREAD_CANCEL_ASYNCHRONOUS, previous_type, 0, 0],
            &[]
        )
        .0,
        0
    );
    assert_eq!(mem().read_u32(previous_type), PTHREAD_CANCEL_DEFERRED);
    assert_eq!(call("pthread_setcanceltype", [99, 0, 0, 0], &[]).0, DARWIN_EINVAL);

    let locale_conventions = call("localeconv", [0, 0, 0, 0], &[]).0;
    assert_eq!(mem().string(mem().read_u32(locale_conventions)), ".");

    let buffer = alloc(64);
    let hello = alloc(16);
    let world = alloc(16);
    for (i, code) in [b'h', b'i', 0].iter().enumerate() {
        mem().write_u32(hello + i as u32 * 4, u32::from(*code));
    }
    for (i, code) in [b'!', 0].iter().enumerate() {
        mem().write_u32(world + i as u32 * 4, u32::from(*code));
    }
    assert_eq!(call("wcscpy", [buffer, hello, 0, 0], &[]).0, buffer);
    assert_eq!(call("wcscat", [buffer, world, 0, 0], &[]).0, buffer);
    assert_eq!(call("wcslen", [buffer, 0, 0, 0], &[]).0, 3);
    assert_eq!(call("wcschr", [buffer, u32::from(b'!'), 0, 0], &[]).0, buffer + 8);
    assert_eq!(call("wcsrchr", [buffer, u32::from(b'h'), 0, 0], &[]).0, buffer);
    assert_eq!(call("wcsstr", [buffer, world, 0, 0], &[]).0, buffer + 8);
    assert_eq!(call("wcsncmp", [buffer, hello, 2, 0], &[]).0, 0);
    assert_ne!(call("wcscmp", [buffer, hello, 0, 0], &[]).0, 0);
    assert!(super::data_address("NSURLErrorFailingURLStringErrorKey").is_some());
}
