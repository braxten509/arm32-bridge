//! Crash handling, safe memory probing, and ARM64 call-chain capture for iOS runs.
//!
//! Used by `loader::run` at startup and re-exported through `loader::report` for callers that
//! probe pointers or log stack traces. Uses `loader::load::describe_address`, `loader::report`,
//! `arm32_bridge::runtime`, and Linux signal/pipe syscalls.
//!
//! Main parts, in order: signal/probing constants and statics, public probing and diagnostic
//! entry points, and private frame-reading and signal-handler helpers.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

const STACK_SIGNAL: i32 = 42;
const FRAME_BYTES: usize = 16;
const WORD_BYTES: usize = 8;
const CRASH_STACK_BYTES: usize = 256 * 1024;
const ADDRESS_TAG_MASK: usize = 0x00ff_ffff_ffff_ffff;

static CRASHING: AtomicBool = AtomicBool::new(false);
static PROBE_PIPE: [AtomicI32; 2] = [AtomicI32::new(-1), AtomicI32::new(-1)];

/// Reads one machine word from a possibly invalid address without faulting.
///
/// Falls back to a kernel pipe copy when `process_vm_readv` is unsupported (such as under QEMU).
pub fn read_word(address: usize) -> Option<usize> {
    let mut word = [0u8; WORD_BYTES];
    if read_memory(address, &mut word) {
        return Some(usize::from_ne_bytes(word));
    }
    if std::io::Error::last_os_error().raw_os_error() == Some(libc::EFAULT) {
        return None;
    }
    static PIPE: std::sync::Mutex<Option<[libc::c_int; 2]>> = std::sync::Mutex::new(None);
    let mut pipe = PIPE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if pipe.is_none() {
        let mut pipe_ends = [-1; 2];
        if unsafe { libc::pipe2(pipe_ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
            return None;
        }
        *pipe = Some(pipe_ends);
    }
    let [read_end, write_end] = pipe.unwrap();
    unsafe {
        // Drain leftovers from an earlier short read so they cannot corrupt this word.
        while libc::read(read_end, word.as_mut_ptr() as *mut _, WORD_BYTES) > 0 {}
        if libc::write(write_end, address as *const _, WORD_BYTES) != WORD_BYTES as isize {
            return None;
        }
        let mut received = 0;
        while received < WORD_BYTES {
            match libc::read(read_end, word[received..].as_mut_ptr() as *mut _, WORD_BYTES - received) {
                bytes_read if bytes_read > 0 => received += bytes_read as usize,
                bytes_read if bytes_read < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) => {
                }
                _ => return None,
            }
        }
        Some(usize::from_ne_bytes(word))
    }
}

/// Captures the calling thread's ARM64 frame-pointer call chain as readable text.
#[inline(never)]
pub fn call_chain() -> String {
    let mut frame: usize;
    unsafe { std::arch::asm!("mov {}, x29", out(reg) frame, options(nomem, nostack)) };
    let mut text = String::new();
    for _ in 0..16 {
        if frame == 0 || !frame.is_multiple_of(WORD_BYTES) {
            break;
        }
        let Some(pair) = read_frame(frame) else {
            break;
        };
        if pair[1] == 0 {
            break;
        }
        text += &format!(" <- {}", super::load::describe_address(pair[1]));
        if pair[0] <= frame {
            break;
        }
        frame = pair[0];
    }
    text
}

/// Schedules an intentional fault after `IOS_CRASH_AT` seconds to test error reporting.
pub fn schedule_test_crash() {
    let Some(seconds) = std::env::var("IOS_CRASH_AT")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
    else {
        return;
    };
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
        super::report::line(&format!("test crash at {seconds} s (IOS_CRASH_AT)"));
        unsafe { std::ptr::read_volatile(std::ptr::dangling::<usize>()) };
    });
}

/// Schedules a one-shot stack dump of every thread after `IOS_STACKS_AT` seconds.
pub fn schedule_stack_dump() {
    let Some(seconds) = std::env::var("IOS_STACKS_AT")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
    else {
        return;
    };
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_stack_request as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
        libc::sigaction(STACK_SIGNAL, &action, std::ptr::null_mut());
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
        super::report::line(&format!("call chains of every thread at {seconds} s:"));
        let current_thread = unsafe { libc::gettid() };
        if let Ok(tasks) = std::fs::read_dir("/proc/self/task") {
            for task in tasks.flatten() {
                let Some(thread_id) = task.file_name().to_str().and_then(|text| text.parse::<i32>().ok()) else {
                    continue;
                };
                if thread_id != current_thread {
                    unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), thread_id, STACK_SIGNAL) };
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
    });
}

/// Installs the alternate signal stack and crash handler for fatal synchronous signals.
pub fn install_crash_handler() {
    unsafe {
        let mut pipe_ends = [-1i32; 2];
        if libc::pipe2(pipe_ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) == 0 {
            PROBE_PIPE[0].store(pipe_ends[0], Ordering::Relaxed);
            PROBE_PIPE[1].store(pipe_ends[1], Ordering::Relaxed);
        }
        let stack = libc::mmap(
            std::ptr::null_mut(),
            CRASH_STACK_BYTES,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        let alternate_stack = libc::stack_t {
            ss_sp: stack,
            ss_flags: 0,
            ss_size: CRASH_STACK_BYTES,
        };
        libc::sigaltstack(&alternate_stack, std::ptr::null_mut());
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_crash as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
        for signal in [
            libc::SIGSEGV,
            libc::SIGBUS,
            libc::SIGILL,
            libc::SIGFPE,
            libc::SIGTRAP,
            libc::SIGABRT,
        ] {
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// Reads a frame record (`saved x29, x30`) without faulting on an unreadable address.
fn read_frame(frame: usize) -> Option<[usize; 2]> {
    let mut pair = [0usize; 2];
    unsafe {
        let local = libc::iovec {
            iov_base: pair.as_mut_ptr() as *mut _,
            iov_len: FRAME_BYTES,
        };
        let remote = libc::iovec {
            iov_base: frame as *mut _,
            iov_len: FRAME_BYTES,
        };
        if libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) == FRAME_BYTES as isize {
            return Some(pair);
        }
        let read_end = PROBE_PIPE[0].load(Ordering::Relaxed);
        let write_end = PROBE_PIPE[1].load(Ordering::Relaxed);
        if read_end < 0 || libc::write(write_end, frame as *const _, FRAME_BYTES) != FRAME_BYTES as isize {
            return None;
        }
        (libc::read(read_end, pair.as_mut_ptr() as *mut _, FRAME_BYTES) == FRAME_BYTES as isize).then_some(pair)
    }
}

/// Reads `output.len()` bytes from a possibly invalid address using `process_vm_readv`.
fn read_memory(address: usize, output: &mut [u8]) -> bool {
    unsafe {
        let local = libc::iovec {
            iov_base: output.as_mut_ptr() as *mut _,
            iov_len: output.len(),
        };
        let remote = libc::iovec {
            iov_base: address as *mut _,
            iov_len: output.len(),
        };
        libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) == output.len() as isize
    }
}

/// Logs the memory mapping and 64 surrounding bytes for each register pointing at readable memory.
fn describe_pointed_memory(registers: &[u64]) {
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let mapping = |address: usize| -> String {
        for row in maps.lines() {
            let mut fields = row.split_whitespace();
            let Some((start, end)) = fields.next().and_then(|range| range.split_once('-')) else {
                continue;
            };
            let (Ok(start), Ok(end)) = (usize::from_str_radix(start, 16), usize::from_str_radix(end, 16)) else {
                continue;
            };
            if address >= start && address < end {
                let rest: Vec<&str> = fields.collect();
                let name = rest.get(4).copied().unwrap_or("(anonymous)");
                return format!("{} +{:#x} in {start:#x}..{end:#x}", name, address - start);
            }
        }
        "not mapped".into()
    };
    let mut seen = Vec::new();
    for (index, &value) in registers.iter().enumerate() {
        // Mask off the top tag byte as ARM64 hardware does for virtual addresses.
        let address = (value as usize) & ADDRESS_TAG_MASK;
        if address < 0x10000 || seen.contains(&address) {
            continue;
        }
        let mut bytes = [0u8; 64];
        if !read_memory(address.wrapping_sub(16), &mut bytes) {
            continue;
        }
        seen.push(address);
        let words: Vec<String> = bytes
            .chunks(WORD_BYTES)
            .map(|chunk| format!("{:016x}", u64::from_le_bytes(chunk.try_into().unwrap())))
            .collect();
        super::report::line(&format!("  x{index} -> {}", mapping(address)));
        super::report::line(&format!(
            "     -16: {} {} | {}",
            words[0],
            words[1],
            words[2..].join(" ")
        ));
    }
}

/// Logs the 32-bit guest registers and `r7` frame chain on a crashing thread when present.
fn describe_guest_state() {
    let Some(registers) = arm32_bridge::engine::runtime::guest_registers() else {
        return;
    };
    let text: Vec<String> = registers
        .iter()
        .enumerate()
        .map(|(index, value)| format!("r{index}={value:#x}"))
        .collect();
    super::report::line(&format!("  guest: {}", text.join(" ")));
    // Apple armv7 keeps r7 as frame pointer: [r7] = caller r7, [r7 + 4] = return address.
    let memory = arm32_bridge::engine::runtime::mem();
    let (mut frame, mut returns) = (registers[7], Vec::new());
    for _ in 0..24 {
        if frame % 4 != 0 || frame < registers[13] || frame.wrapping_sub(registers[13]) > 0x10_0000 {
            break;
        }
        returns.push(format!("{:#x}", memory.read_u32(frame + 4)));
        let next = memory.read_u32(frame);
        if next <= frame {
            break;
        }
        frame = next;
    }
    super::report::line(&format!(
        "  guest call chain (r7): lr={:#x} <- {}",
        registers[14],
        returns.join(" <- ")
    ));
}

/// Prints crash details (fault address, registers, pointed memory, and call chain) and stops.
///
/// A second crash exits immediately and a 10-second alarm caps any deadlock in crash logging.
extern "C" fn on_crash(signal: i32, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    if crate::apple_system::mach::try_handle_mach_exception(signal, info, context) {
        return;
    }
    if CRASHING.swap(true, Ordering::SeqCst) {
        super::report::wait_for_first_stop();
        unsafe { libc::_exit(1) };
    }
    unsafe {
        // The game may have installed its own SIGALRM handler: the cap must still end the program.
        libc::signal(libc::SIGALRM, libc::SIG_DFL);
        libc::alarm(10);
        let context = &*(context as *const libc::ucontext_t);
        let machine_context = &context.uc_mcontext;
        let fault = (*info).si_addr() as usize;
        super::report::line(&format!(
            "CRASH: signal {signal} at {} reading/writing {fault:#x}",
            super::load::describe_address(machine_context.pc as usize)
        ));
        super::report::line(&format!(
            "  called from {}",
            super::load::describe_address(machine_context.regs[30] as usize)
        ));
        let mut text = String::new();
        for (index, value) in machine_context.regs.iter().enumerate() {
            text += &format!("x{index}={value:#x} ");
            if index % 6 == 5 {
                super::report::line(&format!("  {text}"));
                text.clear();
            }
        }
        super::report::line(&format!("  {text}sp={:#x}", machine_context.sp));
        describe_pointed_memory(&machine_context.regs[..29]);
        describe_guest_state();
        let mut frame = machine_context.regs[29] as usize;
        for depth in 0..24 {
            if frame == 0 || !frame.is_multiple_of(WORD_BYTES) {
                break;
            }
            let Some(pair) = read_frame(frame) else {
                super::report::line("  (call chain stops: frame not readable)");
                break;
            };
            if pair[1] == 0 {
                break;
            }
            super::report::line(&format!("  #{depth} {}", super::load::describe_address(pair[1])));
            if pair[0] <= frame {
                break;
            }
            frame = pair[0];
        }
    }
    super::report::finish(1);
}

extern "C" fn on_stack_request(_signal: i32, _info: *mut libc::siginfo_t, context: *mut libc::c_void) {
    unsafe {
        let machine_context = &(*(context as *const libc::ucontext_t)).uc_mcontext;
        let mut text = format!(
            "thread {}: at {}",
            libc::gettid(),
            super::load::describe_address(machine_context.pc as usize)
        );
        text += &format!(
            " <- {}",
            super::load::describe_address(machine_context.regs[30] as usize)
        );
        let mut frame = machine_context.regs[29] as usize;
        for _ in 0..12 {
            if frame == 0 || !frame.is_multiple_of(WORD_BYTES) {
                break;
            }
            let Some(pair) = read_frame(frame) else {
                break;
            };
            if pair[1] == 0 {
                break;
            }
            text += &format!(" <- {}", super::load::describe_address(pair[1]));
            if pair[0] <= frame {
                break;
            }
            frame = pair[0];
        }
        super::report::line(&text);
    }
}
