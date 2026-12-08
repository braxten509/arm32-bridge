//! Per-thread Unicorn engine allocation, background pooling, and crash inspection helpers.
//!
//! Re-exported from `crate::engine::runtime`. Used by `mod.rs`, `parallel`, `guest_lock`, `stubs`,
//! `android::app`, and `android::system_calls::threads`.
//!
//! Each host thread that runs guest code owns one Unicorn engine (sharing the 4 GiB guest memory
//! map). Finished threads return their engine, thread id, and guest stack to a small pool built
//! ahead of time on a background worker thread.
//!
//! Main parts, in order: thread-local engine lifecycle (`engine`, `drop_engine`, `release_engine`),
//! crash diagnostics (`recent_calls`, `guest_registers`), and background pool construction.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};

use unicorn_engine::{Arch, ArmCpuModel, HookType, Mode, Prot, RegisterARM, Unicorn};

use crate::engine::memory;

use super::guest_lock::{gil_held, CURRENT_RUNNER, ENGINE, ENGINE_RETURN};
use super::parallel::{core_registers, forget_runner, make_runner, new_runner, parallel};
use super::platform::platform;
use super::stubs::{on_bad_memory, on_interrupt, CODE_GENERATION, UNICORN_EXCLUSIVE_ADDR_REG, UNICORN_PARALLEL_REG};
use super::suspension;
use super::{mem, shared, GuestCpu, Thread, Uc, MAIN_STACK_SIZE, THREAD_STACK_SIZE};

const SPARE_ENGINES: usize = 2;
const KEPT_ENGINES: usize = 4;

/// Wrapper for pooled engine pointers (each engine lives either in the pool or in one thread).
struct PooledEngine(*mut Uc);
unsafe impl Send for PooledEngine {}

static ENGINE_POOL: (Mutex<Vec<PooledEngine>>, Condvar) = (Mutex::new(Vec::new()), Condvar::new());

/// Returns this thread's engine, taking one from the pool on first use.
///
/// Requires the guest lock (or parallel mode). Re-entry on the same thread reuses the same engine.
pub fn engine() -> &'static mut Uc {
    assert!(gil_held(), "engine used without the guest lock");
    let existing = ENGINE.with(std::cell::Cell::get);
    if !existing.is_null() {
        return unsafe { &mut *existing };
    }
    let mut uc = take_engine();
    adopt_engine(&mut uc);
    let pointer = Box::into_raw(uc);
    ENGINE.with(|cell| cell.set(pointer));
    ENGINE_RETURN.with(|ret| ret.0.set(pointer));
    unsafe { &mut *pointer }
}

/// Test hook simulating Android clearing thread-local slots before `EngineReturn` drops.
#[doc(hidden)]
pub fn lose_engine_slot() {
    ENGINE.with(|cell| cell.set(std::ptr::null_mut()));
}

/// Returns this thread's engine, id, and stack to the pool when a guest thread finishes.
pub fn drop_engine() {
    let slot = ENGINE.with(|cell| cell.replace(std::ptr::null_mut()));
    let kept = ENGINE_RETURN
        .try_with(|ret| ret.0.replace(std::ptr::null_mut()))
        .unwrap_or(std::ptr::null_mut());
    release_engine(if slot.is_null() { kept } else { slot });
}

/// Updates this thread's guest thread pointer (`TPIDRURO`) across the logical thread identity,
/// Unicorn, and the translator without altering the bridge-owned recycled `tls_block`.
pub fn set_thread_pointer(uc: &mut Uc, pointer: u32) {
    uc.get_data()
        .identity
        .tls_pointer
        .store(u64::from(pointer), Ordering::Release);
    if let Some(native) = uc.get_data_mut().native.as_mut() {
        native.state.tls = pointer;
    }
    let _ = uc.reg_write(RegisterARM::C13_C0_3, pointer as u64);
}

/// Returns this thread's active guest thread pointer (`TPIDRURO`).
pub fn thread_pointer(uc: &Uc) -> u32 {
    let logical = uc.get_data().identity.tls_pointer.load(Ordering::Acquire);
    if logical != crate::android::system_calls::threads::TLS_UNSET {
        return logical as u32;
    }
    (platform().thread_pointer)(uc.get_data().tls_block)
}

/// The most recent phone functions called on this thread (for crash reports).
pub fn recent_calls() -> Vec<&'static str> {
    let pointer = ENGINE.with(std::cell::Cell::get);
    if pointer.is_null() {
        return Vec::new();
    }
    unsafe { &*pointer }.get_data().recent.iter().copied().collect()
}

/// This thread's last stored guest registers r0-r15 (for crash reports).
pub fn guest_registers() -> Option<[u32; 16]> {
    let pointer = ENGINE.with(std::cell::Cell::get);
    if pointer.is_null() {
        return None;
    }
    let uc = unsafe { &*pointer };
    Some(std::array::from_fn(|register| uc.reg(register)))
}

pub(super) fn release_engine(existing: *mut Uc) {
    if existing.is_null() {
        return;
    }
    let mut engine_box = unsafe { Box::from_raw(existing) };
    let _ = CURRENT_RUNNER.try_with(|current| current.borrow_mut().take());
    let thread = engine_box.get_data();
    crate::engine::elf_modern::unregister_thread_tls(thread.tls_block, thread.identity.handle);
    if thread.id != 1
        && thread.stack_top != 0
        && thread.identity.custom_stack.is_none()
        && thread.identity.requested_stack_size.is_none()
    {
        shared()
            .free_threads
            .push((thread.id, thread.stack_top, thread.errno_slot, thread.tls_block));
    }
    {
        let thread = engine_box.get_data();
        forget_runner(&thread.runner);
        let mut runner = thread
            .identity
            .runner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if runner.as_ref().is_some_and(|item| Arc::ptr_eq(item, &thread.runner)) {
            *runner = None;
        }
    }
    let (pool, _) = &ENGINE_POOL;
    let mut engines = pool.lock().unwrap_or_else(|poison| poison.into_inner());
    if engines.len() < KEPT_ENGINES {
        let thread = engine_box.get_data_mut();
        let (code_generation, clean) = (thread.code_generation, thread.clean.take());
        *thread = idle_thread(code_generation, clean);
        engines.push(PooledEngine(Box::into_raw(engine_box)));
    }
}

pub(super) fn start_engine_builder() {
    let _ = std::thread::Builder::new().name("arm32-engines".into()).spawn(|| {
        let (pool, wanted) = &ENGINE_POOL;
        loop {
            {
                let mut engines = pool.lock().unwrap_or_else(|poison| poison.into_inner());
                while engines.len() >= SPARE_ENGINES {
                    engines = wanted.wait(engines).unwrap_or_else(|poison| poison.into_inner());
                }
            }
            let engine_pointer = Box::into_raw(Box::new(build_engine()));
            pool.lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .push(PooledEngine(engine_pointer));
        }
    });
}

fn take_engine() -> Box<Uc> {
    let (pool, wanted) = &ENGINE_POOL;
    let taken = pool.lock().unwrap_or_else(|poison| poison.into_inner()).pop();
    wanted.notify_one();
    match taken {
        Some(PooledEngine(pointer)) => unsafe { Box::from_raw(pointer) },
        None => Box::new(build_engine()),
    }
}

fn idle_thread(code_generation: u64, clean: Option<unicorn_engine::Context>) -> Thread {
    Thread {
        identity: Arc::new(crate::android::system_calls::threads::Identity::new(0)),
        id: 0,
        depth: 0,
        fault: None,
        exit_code: None,
        errno_slot: 0,
        tls_block: 0,
        stack_top: 0,
        current_call: "",
        native: None,
        recent: VecDeque::new(),
        runner: make_runner(0, 0, 0, 0, 0),
        code_generation,
        clean,
        resume_at: None,
        phone_depth: 0,
        phone_ticks: 0,
        jump_to: None,
    }
}

fn build_engine() -> Uc {
    let guest_memory = mem();
    let code_generation = CODE_GENERATION.load(Ordering::Acquire);
    let mut uc =
        Unicorn::new_with_data(Arch::ARM, Mode::ARM, idle_thread(code_generation, None)).expect("start Unicorn");
    uc.ctl_set_cpu_model(ArmCpuModel::CORTEX_A15 as i32)
        .expect("pick Cortex-A15 (ARMv7 + NEON)");
    for &(start, end, code) in &memory::layout().regions {
        let protection = if code { Prot::ALL } else { Prot::READ | Prot::WRITE };
        unsafe {
            uc.mem_map_ptr(
                start as u64,
                (end - start) as u64,
                protection,
                guest_memory.host(start).cast(),
            )
            .expect("map guest region");
        }
    }
    // Turn on the floating point / NEON unit: CPACR full access to cp10+cp11, FPEXC.EN.
    uc.reg_write(RegisterARM::C1_C0_2, 0x00F0_0000).unwrap();
    uc.reg_write(RegisterARM::FPEXC, 0x4000_0000).unwrap();
    if parallel() {
        uc.reg_write(UNICORN_PARALLEL_REG, 1).expect("Unicorn parallel mode");
    }
    uc.add_intr_hook(on_interrupt).expect("add stub hook");
    uc.add_mem_hook(HookType::MEM_INVALID, 0, u64::MAX, on_bad_memory)
        .expect("add fault hook");
    let cpsr = uc.reg_read(RegisterARM::CPSR).unwrap() as u32;
    crate::translator::CPSR_FIXED.store(cpsr & 0x3DF, Ordering::Relaxed);
    let mut clean = uc.context_alloc().expect("Unicorn context");
    uc.context_save(&mut clean).expect("save Unicorn context");
    uc.get_data_mut().clean = Some(clean);
    uc
}

fn adopt_engine(uc: &mut Uc) {
    let identity = crate::android::system_calls::threads::current_identity();
    let tls_size = crate::engine::elf_modern::TLS_BLOCK_SIZE;
    let tls_align = crate::engine::elf_modern::TLS_BLOCK_ALIGNMENT;
    let (id, stack_top, errno_slot, tls_block) = {
        let mut shared = shared();
        if let Some((base, size)) = identity.custom_stack {
            let id = shared.next_thread_id;
            shared.next_thread_id += 1;
            let errno_slot = shared.misc_alloc(8, 4);
            let tls_block = shared.misc_alloc(tls_size, tls_align);
            let top = base.wrapping_add(size) & !7;
            (id, top, errno_slot, tls_block)
        } else if let Some(requested_size) = identity.requested_stack_size {
            let id = shared.next_thread_id;
            shared.next_thread_id += 1;
            let stack_top = shared.alloc_stack(requested_size);
            let errno_slot = shared.misc_alloc(8, 4);
            let tls_block = shared.misc_alloc(tls_size, tls_align);
            (id, stack_top, errno_slot, tls_block)
        } else if let Some((id, stack_top, errno_slot, tls_block)) = shared.free_threads.pop() {
            unsafe { std::ptr::write_bytes(mem().host(tls_block), 0, tls_size as usize) };
            mem().write_u64(errno_slot, 0);
            (id, stack_top, errno_slot, tls_block)
        } else {
            let id = shared.next_thread_id;
            shared.next_thread_id += 1;
            let stack_size = if id == 1 { MAIN_STACK_SIZE } else { THREAD_STACK_SIZE };
            let stack_top = shared.alloc_stack(stack_size);
            let errno_slot = shared.misc_alloc(8, 4);
            let tls_block = shared.misc_alloc(tls_size, tls_align);
            (id, stack_top, errno_slot, tls_block)
        }
    };
    crate::engine::elf_modern::initialize_thread_static_tls(tls_block);
    let (code_generation, clean) = {
        let old = uc.get_data_mut();
        (old.code_generation, old.clean.take())
    };
    if let Some(clean) = &clean {
        uc.context_restore(clean).expect("restore Unicorn context");
    }
    let default_tls = (platform().thread_pointer)(tls_block);
    let tls_pointer = match identity.tls_pointer.compare_exchange(
        crate::android::system_calls::threads::TLS_UNSET,
        u64::from(default_tls),
        Ordering::AcqRel,
        Ordering::Acquire,
    ) {
        Ok(_) => default_tls,
        Err(existing) => existing as u32,
    };
    let thread = Thread {
        identity,
        id,
        depth: 0,
        fault: None,
        exit_code: None,
        errno_slot,
        tls_block,
        stack_top,
        current_call: "",
        native: None,
        recent: VecDeque::with_capacity(32),
        runner: new_runner(id, errno_slot, tls_block, tls_pointer, stack_top),
        code_generation,
        clean,
        resume_at: None,
        phone_depth: 0,
        phone_ticks: 0,
        jump_to: None,
    };
    if suspension::enabled() {
        let mut registers = core_registers(uc);
        registers[13] = stack_top;
        thread.runner.suspension.save(suspension::registers(uc, &registers, 0));
    }
    thread
        .identity
        .runner
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get_or_insert_with(|| Arc::clone(&thread.runner));
    let identity = &thread.identity;
    if identity.pending.load(Ordering::SeqCst) & !identity.blocked.load(Ordering::SeqCst) != 0 {
        thread.runner.attention.store(1, Ordering::SeqCst);
    }
    CURRENT_RUNNER.with(|current| *current.borrow_mut() = Some(Arc::clone(&thread.runner)));
    *uc.get_data_mut() = thread;
    uc.reg_write(RegisterARM::C13_C0_3, tls_pointer as u64).unwrap();
    let _ = uc.reg_write(UNICORN_EXCLUSIVE_ADDR_REG, u64::MAX);
}
