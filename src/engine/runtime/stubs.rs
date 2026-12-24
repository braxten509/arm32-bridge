//! Phone-function stand-in table, syscall dispatch, code-cache sync, and Unicorn interrupt hooks.
//!
//! Re-exported from `crate::engine::runtime`. Used by `engines`, `call_guest`, `translator`,
//! `elf`, `iphone_32bit`, and `android::system_calls`.
//!
//! Every imported phone function gets an 8-byte stand-in slot (`svc #index; bx lr` on Unicorn
//! platforms). Fast non-blocking functions run inline via `call_light`, while general functions
//! go through `call_stub` with parking, signal delivery, and slow-call diagnostics.
//!
//! Main parts, in order: `Stub` table and allocation (`stub_for`, `stub_block`, `send_cache`),
//! Unicorn interrupt/syscall hooks, code-change syncing, light/full stub dispatch, and fault stops.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use unicorn_engine::{MemType, RegisterARM, Unicorn};

use crate::engine::log;
use crate::engine::memory;
use crate::engine::missing_list;

use super::call_guest::{call_guest, Args};
use super::guest_lock::{gil_held, share_gil, share_gil_after_time_slice, ENGINE};
use super::parallel::{core_registers, enter_guest, leave_guest, parallel, park, park_registers};
use super::platform::{other_platform, platform, unicorn_allowed, OTHER_PLATFORM};
use super::suspension;
use super::{mem, shared, stats_enabled, ticks, ticks_per_ms, GuestCpu, Handler, Ret, Shared, Thread, Uc};
use super::{FIRST_STUB, GL_CHECK, LR, SP, TRACE};

const SVC: u32 = 0xEF00_0000;
const BX_LR: u32 = 0xE12F_FF1E;
const EXCP_YIELD: u32 = 0x10004;
const SLOW_CALL_MS: u64 = 5;
/// GL/EGL calls that routinely block on vsync or surface buffers only log when genuinely stalled.
const SLOW_SYNC_CALL_MS: u64 = 50;
const KEPT_CODE_CHANGES: usize = 64;
/// Unicorn exclusive monitor address register (local patch in `vendor/unicorn-engine-sys`).
pub(super) const UNICORN_EXCLUSIVE_ADDR_REG: i32 = 141;
/// Unicorn multi-CPU translation flag register (`CF_PARALLEL`; local patch).
pub(super) const UNICORN_PARALLEL_REG: i32 = 143;

/// Phone functions that never block, sleep, re-enter guest code, modify code, or longjmp.
const LIGHT: &[&str] = &[
    "memcpy",
    "__aeabi_memcpy",
    "__aeabi_memcpy4",
    "__aeabi_memcpy8",
    "memmove",
    "__aeabi_memmove",
    "__aeabi_memmove4",
    "__aeabi_memmove8",
    "__memcpy_chk",
    "__memmove_chk",
    "memset",
    "__memset_chk",
    "__aeabi_memset",
    "__aeabi_memset4",
    "__aeabi_memset8",
    "bzero",
    "__aeabi_memclr",
    "__aeabi_memclr4",
    "__aeabi_memclr8",
    "memcmp",
    "memchr",
    "memrchr",
    "strlen",
    "__strlen_chk",
    "strcmp",
    "strncmp",
    "strcasecmp",
    "strncasecmp",
    "strchr",
    "__strchr_chk",
    "strrchr",
    "__strrchr_chk",
    "strstr",
    "malloc",
    "calloc",
    "realloc",
    "free",
    "_ZdlPv",
    "memalign",
    "pthread_getspecific",
    "pthread_setspecific",
    "pthread_self",
    "pthread_mutex_trylock",
    "pthread_mutex_unlock",
    "clock_gettime",
];

static FIRST_USE: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static COUNT_CALLS: AtomicBool = AtomicBool::new(false);
pub(super) static CODE_GENERATION: AtomicU64 = AtomicU64::new(0);
static CODE_CHANGES: Mutex<VecDeque<(u64, u32, u32)>> = Mutex::new(VecDeque::new());

/// Metadata for one phone-function stand-in slot (allocated once and leaked for lock-free access).
pub struct Stub {
    pub name: &'static str,
    pub handler: Option<Handler>,
    /// Call counter incremented only when `counting_calls()` is active.
    pub calls: AtomicU64,
    used: AtomicBool,
    light: Light,
    /// Optional inline Objective-C message-send cache (`translator::send_cache`).
    send_cache: OnceLock<&'static crate::translator::send_cache::SendCache>,
}

#[derive(Clone, Copy, PartialEq)]
enum Light {
    No,
    Yes,
    MutexLock,
}

/// Returns the stand-in metadata for slot `index`.
pub fn stub(index: u32) -> Option<&'static Stub> {
    let pointer = stub_table()
        .get(index.checked_sub(FIRST_STUB)? as usize)?
        .load(Ordering::Acquire);
    unsafe { pointer.as_ref() }
}

/// Returns stub slot indices in the order first called by the game.
pub fn first_use() -> Vec<u32> {
    FIRST_USE.lock().unwrap_or_else(|poison| poison.into_inner()).clone()
}

/// Enables per-stub call counting for stats and CLI reports.
pub fn count_calls() {
    COUNT_CALLS.store(true, Ordering::Relaxed);
}

/// Returns the return-trap address for the next nested guest call on `uc`.
pub fn next_return_trap(uc: &Uc) -> u32 {
    trap_address(uc.get_data().depth)
}

/// Returns the guest address of the stand-in for `name`, allocating it on first use.
pub fn stub_for(name: &str) -> u32 {
    make_stub(&mut shared(), name)
}

/// Returns or creates the inline message-send cache attached to stub `name`.
pub fn send_cache(name: &str) -> &'static crate::translator::send_cache::SendCache {
    let index = (stub_for(name) - memory::layout().stub_base) / 8;
    stub(index)
        .expect("a stub just made")
        .send_cache
        .get_or_init(crate::translator::send_cache::SendCache::leaked)
}

/// Returns the inline message-send cache for slot `index`, if one was attached.
pub fn send_cache_of(index: u32) -> Option<&'static crate::translator::send_cache::SendCache> {
    stub(index)?.send_cache.get().copied()
}

/// Allocates `slots` consecutive 8-byte stand-in slots for an unknown data-or-function import.
pub fn stub_block(name: &str, slots: u32) -> u32 {
    let mut shared = shared();
    if let Some(&index) = shared.stub_by_name.get(name) {
        return memory::layout().stub_base + index * 8;
    }
    let first = make_stub(&mut shared, name);
    for slot in 1..slots {
        make_stub(&mut shared, &format!("{name}+{}", slot * 8));
    }
    first
}

/// Returns every stand-in allocated so far, in slot order.
pub fn stubs() -> Vec<&'static Stub> {
    let count = shared().stub_by_name.len() as u32;
    (FIRST_STUB..FIRST_STUB + count).filter_map(stub).collect()
}

/// Dispatches a direct `svc` instruction from translated guest code according to the active platform.
pub fn native_syscall(uc: &mut Uc, resume: u32) {
    if OTHER_PLATFORM.load(Ordering::Relaxed) {
        let tracking = suspension::enabled();
        if tracking {
            park_registers(uc, resume);
            leave_guest(uc);
        }
        (platform().syscall)(uc, resume);
        if tracking {
            enter_guest(uc);
        }
    } else {
        linux_native_syscall(uc, resume)
    }
}

/// Handles a Linux `svc #0` from translated guest code (`r7` = syscall, `r0..r5` = args).
pub fn linux_native_syscall(uc: &mut Uc, resume: u32) {
    clear_exclusive(uc);
    let number = uc.reg(7);
    let arguments = [0, 1, 2, 3, 4, 5].map(|index| uc.reg(index));
    let resume_before = uc.get_data_mut().resume_at.replace(resume);
    park_registers(uc, resume);
    leave_guest(uc);
    let result = crate::android::system_calls::threads::linux_syscall(uc, number, arguments);
    enter_guest(uc);
    sync_thread_pointer(uc);
    uc.get_data_mut().resume_at = resume_before;
    uc.set_reg(0, result as u32);
}

/// Clears any outstanding `LDREX` exclusive monitor on the live engine (translator or Unicorn).
pub fn clear_exclusive(uc: &mut Uc) {
    match uc.get_data_mut().native.as_mut() {
        Some(native) if native.active => native.state.clear_exclusive(),
        _ => {
            let _ = uc.reg_write(UNICORN_EXCLUSIVE_ADDR_REG, u64::MAX);
        }
    }
}

fn sync_thread_pointer(uc: &mut Uc) {
    let raw = uc.get_data().identity.tls_pointer.load(Ordering::Acquire);
    if raw == crate::android::system_calls::threads::TLS_UNSET {
        return;
    }
    let pointer = raw as u32;
    if let Some(native) = uc.get_data_mut().native.as_mut() {
        native.state.tls = pointer;
    }
    let _ = uc.reg_write(RegisterARM::C13_C0_3, raw);
}

/// Records a guest code modification (`cacheflush`) so every thread drops stale Unicorn blocks.
pub fn note_code_change(start: u32, end: u32) {
    let mut changes = CODE_CHANGES.lock().unwrap_or_else(|poison| poison.into_inner());
    let generation = CODE_GENERATION.load(Ordering::Relaxed) + 1;
    if changes.len() == KEPT_CODE_CHANGES {
        changes.pop_front();
    }
    changes.push_back((generation, start, end));
    CODE_GENERATION.store(generation, Ordering::Release);
}

/// Flushes stale Unicorn translations for code modified since this thread last synchronized.
pub fn sync_unicorn_code(uc: &mut Uc) {
    let seen = uc.get_data().code_generation;
    if CODE_GENERATION.load(Ordering::Acquire) == seen {
        return;
    }
    let changes = CODE_CHANGES.lock().unwrap_or_else(|poison| poison.into_inner());
    let latest = CODE_GENERATION.load(Ordering::Relaxed);
    if changes.front().is_none_or(|&(oldest, _, _)| oldest > seen + 1) {
        let _ = uc.ctl_flush_tb();
    } else {
        for &(_, start, end) in changes.iter().filter(|&&(generation, _, _)| generation > seen) {
            let _ = uc.ctl_remove_cache(start as u64, end as u64);
        }
    }
    drop(changes);
    uc.get_data_mut().code_generation = latest;
}

/// Logs the `count` most frequently called phone functions.
pub fn log_top_calls(count: usize) {
    let mut calls: Vec<(u64, &'static str)> = stubs()
        .iter()
        .map(|stub| (stub.calls.load(Ordering::Relaxed), stub.name))
        .filter(|entry| entry.0 > 0)
        .collect();
    calls.sort_unstable_by(|left, right| right.0.cmp(&left.0));
    let text: Vec<String> = calls
        .iter()
        .take(count)
        .map(|(call_count, name)| format!("{name} {call_count}"))
        .collect();
    log::line(&format!("[calls] {}", text.join(", ")));
}

/// Runs a non-blocking light phone function inline without leaving guest code.
///
/// Returns `false` to fall back to `call_stub` on first use, tracing, GL checking, sampling,
/// GIL mode, or a contended mutex lock.
pub fn call_light(uc: &mut Uc, index: u32) -> bool {
    let Some(stub) = stub(index) else { return false };
    if stub.light == Light::No
        || !parallel()
        || !stub.used.load(Ordering::Relaxed)
        || TRACE.load(Ordering::Relaxed)
        || GL_CHECK.load(Ordering::Relaxed)
        || sampling()
    {
        return false;
    }
    let Some(handler) = stub.handler else { return false };
    let mut args = Args::from_registers(uc);
    let result = if stub.light == Light::MutexLock {
        match crate::android::system_calls::threads::lock_if_free(uc, args.registers[0]) {
            Some(result) => Ret::U32(result),
            None => return false,
        }
    } else {
        uc.get_data_mut().current_call = stub.name;
        handler(uc, &mut args)
    };
    clear_exclusive(uc);
    if counting_calls() {
        stub.calls.fetch_add(1, Ordering::Relaxed);
    }
    write_result(uc, result);
    true
}

/// Fast-lane entry point called directly from translated code to invoke `call_light`.
pub extern "C" fn call_light_from_lane(index: u32) -> u32 {
    let pointer = ENGINE.with(Cell::get);
    if pointer.is_null() {
        return 0;
    }
    call_light(unsafe { &mut *pointer }, index) as u32
}

/// Runs the full phone-function hand-off for stub slot `index`.
pub fn call_stub(uc: &mut Uc, index: u32) {
    let Some(stub) = stub(index) else {
        stop_with_fault(uc, format!("called phone function slot {index}, which was never made"));
        return;
    };
    if counting_calls() {
        stub.calls.fetch_add(1, Ordering::Relaxed);
    }
    if !stub.used.load(Ordering::Relaxed) && !stub.used.swap(true, Ordering::Relaxed) {
        FIRST_USE
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(index);
    }
    let (handler, name, trace) = (stub.handler, stub.name, TRACE.load(Ordering::Relaxed));
    let recent = &mut uc.get_data_mut().recent;
    if recent.len() == 32 {
        recent.pop_front();
    }
    recent.push_back(name);
    if sampling() {
        sample_caller(uc, name);
    }
    clear_exclusive(uc);
    uc.get_data_mut().current_call = name;

    let registers = core_registers(uc);
    let mut args = Args::new([registers[0], registers[1], registers[2], registers[3]], registers[SP]);
    let resume = registers[LR];
    if trace {
        let arg_regs = args.registers;
        log::line(&format!(
            "[call t{}] {name}({:#x}, {:#x}, {:#x}, {:#x}) from {:#x}",
            uc.get_data().id,
            arg_regs[0],
            arg_regs[1],
            arg_regs[2],
            arg_regs[3],
            resume
        ));
    }
    let started = ticks();
    let resume_before = uc.get_data_mut().resume_at.replace(resume);
    park(uc, &registers, resume);
    leave_guest(uc);
    share_gil_after_time_slice();
    let result = match handler {
        Some(handler) => {
            uc.get_data_mut().phone_depth += 1;
            let arg_regs = args.registers;
            let result = handler(uc, &mut args);
            if GL_CHECK.load(Ordering::Relaxed) && name.starts_with("gl") && name != "glGetError" {
                crate::android::system_calls::gles::check_error(name, &arg_regs);
            }
            let spent = ticks().wrapping_sub(started);
            let thread = uc.get_data_mut();
            thread.phone_depth -= 1;
            if thread.phone_depth == 0 {
                thread.phone_ticks += spent;
            }
            if spent >= slow_threshold_ms(name) * ticks_per_ms() {
                let java = if name.starts_with("jni:Call") {
                    crate::android::system_calls::jni_host::last_method()
                } else {
                    String::new()
                };
                log::line(&format!(
                    "[slow] {name} {java} took {:.1} ms (thread {})",
                    spent as f64 / ticks_per_ms() as f64,
                    uc.get_data().id
                ));
            }
            result
        }
        None => {
            let caller = uc.reg(LR);
            missing_list::called("function", name, || format!("{caller:#010x}"));
            let mut shared = shared();
            if !shared.missing.iter().any(|missing| missing == name) {
                shared.missing.push(name.to_string());
                log::line(&format!("[bridge] no handler yet for {name}; returning 0"));
            }
            Ret::U32(0)
        }
    };
    enter_guest(uc);
    sync_thread_pointer(uc);
    let jumped = matches!(result, Ret::Jumped);
    write_result(uc, result);
    if !jumped && gil_held() {
        crate::android::system_calls::signals::deliver_pending_on(uc);
    }
    uc.get_data_mut().resume_at = resume_before;
}

/// Writes a handler's return value into r0 (or r0:r1) following ARM32 softfp rules.
pub fn write_result(cpu: &mut impl GuestCpu, result: Ret) {
    match result {
        Ret::Void | Ret::Jumped => {}
        Ret::U32(value) => cpu.set_reg(0, value),
        Ret::F32(value) => cpu.set_reg(0, value.to_bits()),
        Ret::U64(value) => {
            cpu.set_reg(0, value as u32);
            cpu.set_reg(1, (value >> 32) as u32);
        }
        Ret::F64(value) => {
            let bits = value.to_bits();
            cpu.set_reg(0, bits as u32);
            cpu.set_reg(1, (bits >> 32) as u32);
        }
    }
}

pub fn stop_with_fault(uc: &mut Uc, message: String) {
    if uc.get_data().fault.is_none() {
        uc.get_data_mut().fault = Some(message);
    }
    uc.stop();
}

pub(super) fn trap_address(depth: u32) -> u32 {
    memory::stub_base() + depth * 8
}

pub(super) fn on_interrupt(uc: &mut Unicorn<'_, Thread>, interrupt: u32) {
    let uc = as_static(uc);
    if interrupt == EXCP_YIELD {
        let thumb = (uc.reg_read(RegisterARM::CPSR).unwrap() as u32 >> 5) & 1;
        let resume = uc.pc_read().unwrap() as u32 | thumb;
        if !crate::translator::check::replaying() {
            share_gil(uc, resume);
        }
        return;
    }
    let pc = uc.pc_read().unwrap() as u32;
    let svc_address = pc.wrapping_sub(4);
    let in_stub_area = memory::in_stub_area(svc_address);
    if interrupt == 2 && !in_stub_area && !unicorn_allowed() {
        stop_with_fault(
            uc,
            format!("{} system call at {svc_address:#010x} inside Unicorn", platform().name),
        );
        return;
    }
    if interrupt == 2 && !in_stub_area {
        let number = uc.reg_read(RegisterARM::R7).unwrap() as u32;
        let registers = [
            RegisterARM::R0,
            RegisterARM::R1,
            RegisterARM::R2,
            RegisterARM::R3,
            RegisterARM::R4,
            RegisterARM::R5,
        ];
        let arguments = registers.map(|register| uc.reg_read(register).unwrap() as u32);
        clear_exclusive(uc);
        let thumb = (uc.reg_read(RegisterARM::CPSR).unwrap() as u32 >> 5) & 1;
        let resume_before = uc.get_data_mut().resume_at.replace(pc | thumb);
        park_registers(uc, pc | thumb);
        leave_guest(uc);
        let result = crate::android::system_calls::threads::linux_syscall(uc, number, arguments);
        enter_guest(uc);
        sync_thread_pointer(uc);
        uc.get_data_mut().resume_at = resume_before;
        uc.reg_write(RegisterARM::R0, result as u32 as u64).unwrap();
        if uc.get_data().fault.is_some() || uc.get_data().exit_code.is_some() {
            uc.stop();
        }
        return;
    }
    if interrupt != 2 {
        let lr = uc.reg_read(RegisterARM::LR).unwrap();
        stop_with_fault(
            uc,
            format!("CPU exception {interrupt} at pc {pc:#010x} (lr {lr:#010x})"),
        );
        return;
    }
    let index = mem().read_u32(svc_address) & 0x00FF_FFFF;
    call_stub(uc, index);
    if let Some(target) = uc.get_data_mut().jump_to.take() {
        uc.reg_write(RegisterARM::PC, u64::from(target)).unwrap();
    }
    if uc.get_data().fault.is_some() || uc.get_data().exit_code.is_some() {
        uc.stop();
    }
}

pub(super) fn on_bad_memory(
    uc: &mut Unicorn<'_, Thread>,
    kind: MemType,
    address: u64,
    size: usize,
    _value: i64,
) -> bool {
    let uc = as_static(uc);
    let pc = uc.pc_read().unwrap_or(0);
    let lr = uc.reg_read(RegisterARM::LR).unwrap_or(0);
    let message =
        format!("bad memory access ({kind:?}, {size} bytes at {address:#010x}) at pc {pc:#010x} (lr {lr:#010x})");
    if uc.get_data().fault.is_none() {
        uc.get_data_mut().fault = Some(message);
    }
    false
}

fn light_kind(name: &str, handler: Option<Handler>) -> Light {
    match name {
        _ if handler.is_none() => Light::No,
        "pthread_mutex_lock" if !other_platform() => Light::MutexLock,
        "pthread_mutex_lock" => Light::No,
        _ if LIGHT.contains(&name) => Light::Yes,
        _ => Light::No,
    }
}

fn stub_table() -> &'static [AtomicPtr<Stub>] {
    static TABLE: OnceLock<Box<[AtomicPtr<Stub>]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (0..memory::layout().stub_size / 8)
            .map(|_| AtomicPtr::new(std::ptr::null_mut()))
            .collect()
    })
}

fn counting_calls() -> bool {
    COUNT_CALLS.load(Ordering::Relaxed) || stats_enabled()
}

fn make_stub(shared: &mut Shared, name: &str) -> u32 {
    let stub_base = memory::layout().stub_base;
    if let Some(&index) = shared.stub_by_name.get(name) {
        return stub_base + index * 8;
    }
    let index = FIRST_STUB + shared.stub_by_name.len() as u32;
    assert!(index * 8 < memory::layout().stub_size, "too many stubs");
    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
    let handler = (platform().resolve_stub)(name);
    if handler.is_none() {
        missing_list::needed("function", missing_list::State::Needed, [name.to_string()]);
    }
    let light = light_kind(name, handler);
    let stub = Stub {
        name: leaked,
        handler,
        calls: AtomicU64::new(0),
        used: AtomicBool::new(false),
        light,
        send_cache: OnceLock::new(),
    };
    stub_table()[(index - FIRST_STUB) as usize].store(Box::into_raw(Box::new(stub)), Ordering::Release);
    shared.stub_by_name.insert(name.to_string(), index);
    let address = stub_base + index * 8;
    if unicorn_allowed() {
        mem().write_u32(address, SVC | index);
        mem().write_u32(address + 4, BX_LR);
    }
    address
}

fn as_static<'a, 'b>(uc: &'a mut Unicorn<'b, Thread>) -> &'a mut Uc {
    unsafe { std::mem::transmute::<&'a mut Unicorn<'b, Thread>, &'a mut Uc>(uc) }
}

fn sampling() -> bool {
    static SAMPLING: OnceLock<bool> = OnceLock::new();
    *SAMPLING.get_or_init(|| {
        crate::translator::property("debug.arm32bridge.sample").is_some_and(|value| value == "1" || value == "2")
    })
}

fn sample_caller(uc: &mut Uc, name: &str) {
    thread_local! {
        static LAST: Cell<u64> = const { Cell::new(0) };
    }
    let now = ticks();
    if now.wrapping_sub(LAST.with(Cell::get)) < 500 * ticks_per_ms() {
        return;
    }
    LAST.with(|last| last.set(now));
    let sp = uc.reg(13);
    let guest_memory = mem();
    let words = (uc.get_data().stack_top.saturating_sub(sp) / 4).min(1024);
    let stack: Vec<u32> = (0..words).map(|i| guest_memory.read_u32(sp + i * 4)).collect();
    let callers: Vec<String> = stack
        .iter()
        .filter(|&&word| (memory::LIB_BASE..memory::LIB_END).contains(&word) && memory::executable(word & !1))
        .take(16)
        .map(|word| format!("{word:#x}"))
        .collect();
    let pmip = shared().guest_exports.get("mono_pmip").copied();
    let mut managed = Vec::new();
    let resolve = crate::translator::property("debug.arm32bridge.sample").as_deref() == Some("2");
    if let (Some(pmip), true) = (pmip, resolve) {
        for &word in stack
            .iter()
            .filter(|&&word| (memory::HEAP_BASE..memory::MMAP_END).contains(&word))
        {
            if managed.len() >= 12 {
                break;
            }
            if let Ok(text) = call_guest(uc, pmip, &[word]) {
                let text = text as u32;
                if text != 0 {
                    managed.push(guest_memory.string(text));
                }
            }
        }
    }
    log::line(&format!(
        "[sample t{}] {name} lr={:#x} r0={:#x} sp={sp:#x} stack: {} managed: {}",
        uc.get_data().id,
        uc.reg(14),
        uc.reg(0),
        callers.join(" "),
        managed.join(" | ")
    ));
}

fn slow_threshold_ms(name: &str) -> u64 {
    match name {
        "eglSwapBuffers"
        | "eglSwapBuffersWithDamageKHR"
        | "eglSwapBuffersWithDamageEXT"
        | "glClear"
        | "glFinish"
        | "glFlush" => SLOW_SYNC_CALL_MS,
        _ => SLOW_CALL_MS,
    }
}
