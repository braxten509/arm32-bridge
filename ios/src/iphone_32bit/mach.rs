//! Mach memory, port, thread-state, and pthread stack queries for 32-bit iPhone games.
//!
//! Used by `super::register_all` and `super::system_tests`. Uses
//! `arm32_bridge::android::system_calls` (forwarding `mmap`/`munmap`/`mprotect` and thread
//! stack lookups), `crate::apple_system::phone_models` and `arm32_bridge::engine::{memory, runtime, virtual_memory}`.
//!
//! `vm_allocate` and `vm_map` return zeroed page-aligned guest blocks (`vm_map` honours an
//! alignment mask), `vm_read_overwrite` checks guest region bounds (returning
//! `KERN_INVALID_ADDRESS` for crash reporters), and a thread port is the guest thread handle.
//!
//! Main parts, in order: Mach status and layout constants, `register` (memory, ports, threads,
//! stacks, and data imports), and private helpers (`android`, `aligned_block`, `mapped`,
//! `this_thread_port`, `stack`).

use arm32_bridge::android::system_calls::{self, threads};
use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, Handler, Ret, Uc};
use arm32_bridge::engine::{memory, virtual_memory};
use arm32_bridge::handler;

use super::function;
use crate::apple_system::phone_models;
use crate::loader::symbols;

const KERN_SUCCESS: u32 = 0;
const KERN_INVALID_ADDRESS: u32 = 1;
const KERN_NO_SPACE: u32 = 3;
const KERN_INVALID_ARGUMENT: u32 = 4;
const KERN_FAILURE: u32 = 5;
const KERN_INVALID_RIGHT: u32 = 17;
const MACH_SEND_INVALID_DEST: u32 = 0x1000_0003;
const MACH_TASK_PORT: u32 = 0x103;
const MACH_HOST_SELF_PORT: u32 = 0x203;
const HOST_VM_INFO_FLAVOR: u32 = 2;
const HOST_VM_INFO_MAX_WORDS: usize = 15;
const TASK_BASIC_INFO_32_FLAVOR: u32 = 4;
const TASK_BASIC_INFO_64_FLAVOR: u32 = 5;
const TASK_BASIC_INFO_64_ALT_FLAVOR: u32 = 18;
const MACH_TASK_BASIC_INFO_FLAVOR: u32 = 20;
const BYTES_PER_KIBIBYTE: u64 = 1024;
const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;

const VM_FLAGS_ANYWHERE: u32 = 1;
const MACH_PORT_RIGHT_SEND: u32 = 0;
const MACH_PORT_RIGHT_DEAD_NAME: u32 = 4;
/// ARM_THREAD_STATE: r0-r12, sp, lr, pc, cpsr.
const ARM_THREAD_STATE: u32 = 1;
const ARM_THREAD_STATE_COUNT: u32 = 17;
const PROTECTION_MASK: u32 = 7;

/// Registers 32-bit Mach VM, port, thread-state, stack-query, and Mach data symbols.
pub fn register() {
    runtime::enable_thread_suspension();
    function(
        "mach_thread_self",
        handler!(|uc, args| Ret::U32(this_thread_port())).unwrap(),
    );
    function("mach_host_self", |_uc, _args| Ret::U32(MACH_HOST_SELF_PORT));
    function("thread_policy_set", |_uc, _args| Ret::U32(KERN_SUCCESS));
    function(
        "mach_wait_until",
        handler!(|_uc, args| {
            let deadline = args.u64();
            let target = libc::timespec {
                tv_sec: (deadline / NANOSECONDS_PER_SECOND) as libc::time_t,
                tv_nsec: (deadline % NANOSECONDS_PER_SECOND) as libc::c_long,
            };
            runtime::without_gil(|| unsafe {
                libc::clock_nanosleep(
                    libc::CLOCK_MONOTONIC,
                    libc::TIMER_ABSTIME,
                    &target,
                    std::ptr::null_mut(),
                );
            });
            Ret::U32(KERN_SUCCESS)
        })
        .unwrap(),
    );
    function(
        "host_page_size",
        handler!(|_uc, args| {
            let (_host, out) = (args.u32(), args.u32());
            if out == 0 {
                return Ret::U32(KERN_INVALID_ARGUMENT);
            }
            mem().write_u32(out, memory::PAGE);
            Ret::U32(KERN_SUCCESS)
        })
        .unwrap(),
    );
    function(
        "host_statistics",
        handler!(|_uc, args| {
            let (_host, flavor, info, count) = (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(fill_host_statistics(flavor, info, count))
        })
        .unwrap(),
    );
    function(
        "task_info",
        handler!(|_uc, args| {
            let (_task, flavor, info, count) = (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(fill_task_info(flavor, info, count))
        })
        .unwrap(),
    );
    function(
        "semaphore_create",
        handler!(|_uc, args| {
            let (task, out, policy, value) = (args.u32(), args.u32(), args.i32(), args.i32());
            if out == 0 {
                return Ret::U32(KERN_INVALID_ARGUMENT);
            }
            let Some(host_function) =
                host_mach_function::<extern "C" fn(u32, *mut u32, i32, i32) -> i32>("semaphore_create")
            else {
                return Ret::U32(KERN_FAILURE);
            };
            let mut port = 0u32;
            let result = host_function(task, &mut port, policy, value);
            if result == 0 {
                mem().write_u32(out, port);
            }
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    function(
        "semaphore_destroy",
        handler!(|_uc, args| {
            let (task, port) = (args.u32(), args.u32());
            let Some(host_function) = host_mach_function::<extern "C" fn(u32, u32) -> i32>("semaphore_destroy") else {
                return Ret::U32(KERN_FAILURE);
            };
            Ret::U32(host_function(task, port) as u32)
        })
        .unwrap(),
    );
    function(
        "semaphore_signal",
        handler!(|_uc, args| {
            let port = args.u32();
            let Some(host_function) = host_mach_function::<extern "C" fn(u32) -> i32>("semaphore_signal") else {
                return Ret::U32(KERN_FAILURE);
            };
            Ret::U32(host_function(port) as u32)
        })
        .unwrap(),
    );
    function(
        "semaphore_wait",
        handler!(|_uc, args| {
            let port = args.u32();
            let Some(host_function) = host_mach_function::<extern "C" fn(u32) -> i32>("semaphore_wait") else {
                return Ret::U32(KERN_FAILURE);
            };
            let result = runtime::without_gil(|| host_function(port));
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    // vm_allocate(task, vm_address_t *address, size, flags): fixed requests never overwrite
    // existing regions, and unmapped guest gaps cannot be mapped, so fixed asks return KERN_NO_SPACE.
    function(
        "vm_allocate",
        handler!(|uc, args| {
            let (_task, address, size, flags) = (args.u32(), args.u32(), args.u32(), args.u32());
            if flags & VM_FLAGS_ANYWHERE == 0 {
                return Ret::U32(KERN_NO_SPACE);
            }
            let protection = (libc::PROT_READ | libc::PROT_WRITE) as u32;
            let map_flags = (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS) as u32;
            match android(uc, "mmap", &[0, size, protection, map_flags, u32::MAX, 0]) {
                Ret::U32(block) if block != u32::MAX => {
                    mem().write_u32(address, block);
                    Ret::U32(KERN_SUCCESS)
                }
                _ => Ret::U32(KERN_NO_SPACE),
            }
        })
        .unwrap(),
    );
    function(
        "vm_deallocate",
        handler!(|uc, args| {
            let (_task, address, size) = (args.u32(), args.u32(), args.u32());
            android(uc, "munmap", &[address, size]);
            Ret::U32(KERN_SUCCESS)
        })
        .unwrap(),
    );
    // vm_protect(task, address, size, set_maximum, protection): VM_PROT_* match PROT_*.
    function(
        "vm_protect",
        handler!(|uc, args| {
            let (_task, address, size, _set_maximum, protection) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if !mapped(address, size) {
                return Ret::U32(KERN_INVALID_ADDRESS);
            }
            android(uc, "mprotect", &[address, size, protection & PROTECTION_MASK]);
            Ret::U32(KERN_SUCCESS)
        })
        .unwrap(),
    );
    // vm_read_overwrite(task, address, size, data, vm_size_t *out_size)
    function(
        "vm_read_overwrite",
        handler!(|uc, args| {
            let (_task, address, size, data, out_size) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if !mapped(address, size) || !mapped(data, size) {
                return Ret::U32(KERN_INVALID_ADDRESS);
            }
            let memory = mem();
            unsafe { std::ptr::copy(memory.host(address), memory.host(data), size as usize) };
            if out_size != 0 {
                memory.write_u32(out_size, size);
            }
            Ret::U32(KERN_SUCCESS)
        })
        .unwrap(),
    );
    // Ports handed out (task, host, threads) are plain send rights with nothing behind them.
    function(
        "mach_port_deallocate",
        handler!(|uc, args| Ret::U32(KERN_SUCCESS)).unwrap(),
    );
    function(
        "mach_port_mod_refs",
        handler!(|uc, args| {
            let (_task, _name, right) = (args.u32(), args.u32(), args.u32());
            Ret::U32(if matches!(right, MACH_PORT_RIGHT_SEND | MACH_PORT_RIGHT_DEAD_NAME) {
                KERN_SUCCESS
            } else {
                KERN_INVALID_RIGHT
            })
        })
        .unwrap(),
    );
    // Android has no Mach ports, messages, exception ports, or shared memory entries.
    for name in [
        "mach_port_allocate",
        "mach_port_insert_right",
        "mach_port_move_member",
        "mach_port_request_notification",
        "task_get_exception_ports",
        "task_set_exception_ports",
        "task_swap_exception_ports",
        "thread_get_exception_ports",
        "thread_set_exception_ports",
        "thread_swap_exception_ports",
        "thread_info",
        "mach_make_memory_entry_64",
    ] {
        function(name, |_uc, _args| Ret::U32(KERN_FAILURE));
    }
    // vm_map(task, &address, size, mask, flags, object, offset, copy, current, maximum, inherit):
    // with no memory entries here, only fresh zero-filled memory can be mapped. `mask` asks for
    // a start with those bits clear (JavaScriptCore asks this for its 16 KB heap blocks). As in
    // `task_threads`, a result pointer that cannot be written is refused before anything is mapped.
    function(
        "vm_map",
        handler!(|uc, args| {
            let (_task, address, size, mask, flags, object) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let (_offset, _copy, protection) = (args.u32(), args.u32(), args.u32());
            if object != 0 {
                return Ret::U32(KERN_FAILURE);
            }
            if size == 0 {
                return Ret::U32(KERN_INVALID_ARGUMENT);
            }
            if !writable(address, 4) {
                return Ret::U32(KERN_INVALID_ADDRESS);
            }
            if flags & VM_FLAGS_ANYWHERE == 0 {
                return Ret::U32(KERN_NO_SPACE);
            }
            match aligned_block(uc, size, mask, protection & PROTECTION_MASK) {
                Some(block) => {
                    mem().write_u32(address, block);
                    Ret::U32(KERN_SUCCESS)
                }
                None => Ret::U32(KERN_NO_SPACE),
            }
        })
        .unwrap(),
    );
    // No port can receive here, so every send's destination is invalid.
    function(
        "mach_msg",
        handler!(|uc, args| Ret::U32(MACH_SEND_INVALID_DEST)).unwrap(),
    );
    for name in [
        "exception_raise",
        "exception_raise_state",
        "exception_raise_state_identity",
    ] {
        function(name, |_engine, _arguments| Ret::U32(MACH_SEND_INVALID_DEST));
    }
    function(
        "task_threads",
        handler!(|uc, args| {
            let (task, address, count) = (args.u32(), args.u32(), args.u32());
            if task != MACH_TASK_PORT {
                return Ret::U32(KERN_INVALID_ARGUMENT);
            }
            if !writable(address, 4) || !writable(count, 4) {
                return Ret::U32(KERN_INVALID_ADDRESS);
            }
            let ports = runtime::thread_ports();
            let size = ports.len() as u32 * 4;
            let flags = (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS) as u32;
            let protection = (libc::PROT_READ | libc::PROT_WRITE) as u32;
            let Ret::U32(block) = android(uc, "mmap", &[0, size, protection, flags, u32::MAX, 0]) else {
                return Ret::U32(KERN_NO_SPACE);
            };
            if block == u32::MAX {
                return Ret::U32(KERN_NO_SPACE);
            }
            for (index, port) in ports.iter().enumerate() {
                mem().write_u32(block + index as u32 * 4, *port);
            }
            mem().write_u32(address, block);
            mem().write_u32(count, ports.len() as u32);
            Ret::U32(KERN_SUCCESS)
        })
        .unwrap(),
    );
    function(
        "thread_suspend",
        handler!(|_uc, args| Ret::U32(if runtime::suspend_thread(args.u32()) {
            KERN_SUCCESS
        } else {
            KERN_FAILURE
        }))
        .unwrap(),
    );
    function(
        "thread_resume",
        handler!(|_uc, args| Ret::U32(if runtime::resume_thread(args.u32()) {
            KERN_SUCCESS
        } else {
            KERN_FAILURE
        }))
        .unwrap(),
    );
    function(
        "thread_get_state",
        handler!(|uc, args| {
            let (thread, flavor, state, count) = (args.u32(), args.u32(), args.u32(), args.u32());
            let memory = mem();
            if flavor != ARM_THREAD_STATE {
                return Ret::U32(KERN_INVALID_ARGUMENT);
            }
            if !writable(count, 4) {
                return Ret::U32(KERN_INVALID_ADDRESS);
            }
            if memory.read_u32(count) < ARM_THREAD_STATE_COUNT {
                return Ret::U32(KERN_INVALID_ARGUMENT);
            }
            if !writable(state, ARM_THREAD_STATE_COUNT * 4) {
                return Ret::U32(KERN_INVALID_ADDRESS);
            }
            let registers = if thread == this_thread_port() {
                runtime::calling_registers(uc)
            } else {
                runtime::suspended_registers(thread)
            };
            let Some(registers) = registers else {
                return Ret::U32(KERN_FAILURE);
            };
            for (index, value) in registers.into_iter().enumerate() {
                memory.write_u32(state + index as u32 * 4, value);
            }
            memory.write_u32(count, ARM_THREAD_STATE_COUNT);
            Ret::U32(KERN_SUCCESS)
        })
        .unwrap(),
    );
    // Apple's stack address is the top of the stack (it grows down from there).
    function(
        "pthread_get_stackaddr_np",
        handler!(|uc, args| Ret::U32(stack(uc, args.u32()).0)).unwrap(),
    );
    function(
        "pthread_get_stacksize_np",
        handler!(|uc, args| Ret::U32(stack(uc, args.u32()).1)).unwrap(),
    );
    super::data_words("vm_page_size", vec![memory::PAGE]);
    // NDR_record: Mach data representation descriptor (little-endian ints, IEEE floats).
    super::data_bytes("NDR_record", vec![0, 0, 0, 0, 1, 0, 0, 0], 4);
}

/// Runs one of the translator's Android handlers with `words` (spilling past `r3` to scratch memory).
fn android(uc: &mut Uc, name: &str, words: &[u32]) -> Ret {
    let handler: Handler = system_calls::handler_for(name).unwrap_or_else(|| panic!("no Android handler for {name}"));
    let mut registers = [0; 4];
    let stack = super::alloc(16);
    for (i, word) in words.iter().enumerate() {
        match registers.get_mut(i) {
            Some(register) => *register = *word,
            None => mem().write_u32(stack + (i as u32 - 4) * 4, *word),
        }
    }
    let result = handler(uc, &mut Args::new(registers, stack));
    super::free(stack);
    result
}

/// Maps fresh zero-filled guest memory of `size` bytes whose start has every `mask` bit clear:
/// maps extra room, then gives back the pieces before and after the aligned part.
fn aligned_block(uc: &mut Uc, size: u32, mask: u32, protection: u32) -> Option<u32> {
    let page = virtual_memory::host_page_size().max(memory::PAGE);
    let alignment = (mask | (page - 1)).checked_add(1)?.checked_next_power_of_two()?;
    let size = size.checked_add(page - 1)? & !(page - 1);
    let span = size.checked_add(alignment - page)?;
    let map_flags = (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS) as u32;
    let Ret::U32(block) = android(uc, "mmap", &[0, span, protection, map_flags, u32::MAX, 0]) else {
        return None;
    };
    if block == u32::MAX {
        return None;
    }
    let start = block.next_multiple_of(alignment);
    let (end, span_end) = (start + size, block + span);
    if start > block {
        android(uc, "munmap", &[block, start - block]);
    }
    if span_end > end {
        android(uc, "munmap", &[end, span_end - end]);
    }
    Some(start)
}

/// Reports whether `[start, start + length)` lies inside a mapped guest memory region.
fn mapped(start: u32, length: u32) -> bool {
    let Some(end) = start.checked_add(length) else {
        return false;
    };
    start != 0
        && memory::layout()
            .regions
            .iter()
            .any(|&(from, to, _)| from <= start && end <= to)
}

fn writable(address: u32, length: u32) -> bool {
    address != 0
        && address
            .checked_add(length)
            .is_some_and(|end| memory::layout().mapped_writable(address, u64::from(end)))
}

fn this_thread_port() -> u32 {
    threads::current_handle()
}

/// Returns `(stack_top, stack_size)` for `thread` to answer `pthread_get_stack*_np`.
fn stack(uc: &Uc, thread: u32) -> (u32, u32) {
    if thread == threads::current_handle() {
        let data = uc.get_data();
        let size = if data.id == 1 {
            runtime::MAIN_STACK_SIZE
        } else {
            // The size the game asked for, or that of the stack it brought itself.
            threads::guest_stack(thread).map_or(runtime::THREAD_STACK_SIZE, |(_, size)| size)
        };
        return (data.stack_top, size);
    }
    threads::guest_stack(thread).unwrap_or((0, 0))
}

fn host_mach_function<T: Copy>(name: &str) -> Option<T> {
    let (address, symbols::Kind::Function) = symbols::lookup(name)? else {
        return None;
    };
    Some(unsafe { std::mem::transmute_copy(&address) })
}

fn read_memory_info(key: &str) -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with(key))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|number| number.parse::<u64>().ok())
        })
        .unwrap_or(0)
        * BYTES_PER_KIBIBYTE
}

fn fill_host_statistics(flavor: u32, info: u32, count: u32) -> u32 {
    if info == 0 || count == 0 {
        return KERN_INVALID_ARGUMENT;
    }
    if flavor != HOST_VM_INFO_FLAVOR {
        return KERN_FAILURE;
    }
    let memory = mem();
    let available_words = memory.read_u32(count) as usize;
    if available_words < 4 {
        return KERN_INVALID_ARGUMENT;
    }
    let written_words = available_words.min(HOST_VM_INFO_MAX_WORDS);
    let page = u64::from(memory::PAGE);
    let total = phone_models::memory_bytes();
    let available = read_memory_info("MemAvailable:").min(total / 2);
    let free_pages = (available / page) as u32;
    let used_pages = ((total - available) / page) as u32;
    for index in 0..written_words {
        memory.write_u32(info + index as u32 * 4, 0);
    }
    let values = [free_pages, used_pages / 2, used_pages / 4, used_pages / 4];
    for (index, value) in values.iter().enumerate() {
        memory.write_u32(info + index as u32 * 4, *value);
    }
    memory.write_u32(count, written_words as u32);
    KERN_SUCCESS
}

fn fill_task_info(flavor: u32, info: u32, count: u32) -> u32 {
    if info == 0 || count == 0 {
        return KERN_INVALID_ARGUMENT;
    }
    let required_words = match flavor {
        // 32-bit TASK_BASIC_INFO_32 (4): 8 words (32 bytes).
        TASK_BASIC_INFO_32_FLAVOR => 8usize,
        // TASK_BASIC_INFO_64 (5) / TASK_BASIC_INFO_64_2 (18) under #pragma pack(4): 10 words (40 bytes).
        TASK_BASIC_INFO_64_FLAVOR | TASK_BASIC_INFO_64_ALT_FLAVOR => 10usize,
        // MACH_TASK_BASIC_INFO (20): 12 words (48 bytes).
        MACH_TASK_BASIC_INFO_FLAVOR => 12usize,
        _ => return KERN_FAILURE,
    };
    let memory = mem();
    let available_words = memory.read_u32(count) as usize;
    if available_words < required_words {
        return KERN_INVALID_ARGUMENT;
    }
    let resident = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|text| {
            text.split_whitespace()
                .nth(1)
                .and_then(|number| number.parse::<u64>().ok())
        })
        .unwrap_or(0)
        * u64::from(memory::PAGE);
    for index in 0..required_words {
        memory.write_u32(info + index as u32 * 4, 0);
    }
    match flavor {
        TASK_BASIC_INFO_32_FLAVOR => {
            memory.write_u32(info + 4, phone_models::memory_bytes_32bit());
            memory.write_u32(info + 8, resident as u32);
        }
        TASK_BASIC_INFO_64_FLAVOR | TASK_BASIC_INFO_64_ALT_FLAVOR => {
            memory.write_u64(info + 4, phone_models::memory_bytes());
            memory.write_u64(info + 12, resident);
        }
        MACH_TASK_BASIC_INFO_FLAVOR => {
            memory.write_u64(info, phone_models::memory_bytes());
            memory.write_u64(info + 8, resident);
            memory.write_u64(info + 16, resident);
        }
        _ => unreachable!(),
    }
    memory.write_u32(count, required_words as u32);
    KERN_SUCCESS
}
