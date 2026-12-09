//! ARM32 softfp argument readers (`Args`, `VaList`) and host-to-guest call entry points.
//!
//! Re-exported from `crate::engine::runtime`. Used by every phone-function handler, `elf`,
//! `android::app`, `game_tweaks`, and `iphone_32bit`.
//!
//! Lays out 32-bit and 64-bit arguments according to Android EABI or Apple APCS rules, saves
//! nested register contexts, and invokes either the translator or Unicorn until the return trap.
//!
//! Main parts, in order: `Args`, `ArgSource`, `VaList`, `Arg`, `call_guest` / `call_guest_with`,
//! `call_guest_native`, `start_guest`, and `lay_out_arguments`.

use std::sync::atomic::Ordering;

use unicorn_engine::RegisterARM;

use super::guest_lock::{share_gil, unicorn_run_ended, unicorn_run_started};
use super::parallel::{attention_flag_address, enter_guest, leave_guest, parallel, park_registers, IN_GUEST};
use super::platform::{packed_pairs, GuestRules};
use super::stubs::{clear_exclusive, sync_unicorn_code, trap_address};
use super::suspension;
use super::{live_native, mem, GuestCpu, Uc, LR, MAX_DEPTH, SP};

/// Reads arguments the way an ARM32 softfp caller passes them (`r0-r3`, then stack).
pub struct Args {
    pub registers: [u32; 4],
    next_register: usize,
    stack: u32,
    /// Where the stacked arguments start: the caller's stack pointer.
    stack_start: u32,
}

impl Args {
    pub fn from_registers(cpu: &impl GuestCpu) -> Args {
        Args {
            registers: [cpu.reg(0), cpu.reg(1), cpu.reg(2), cpu.reg(3)],
            next_register: 0,
            stack: cpu.reg(SP),
            stack_start: cpu.reg(SP),
        }
    }

    /// Creates an argument reader from `registers` (`r0-r3`) and guest stack pointer `stack`.
    pub fn new(registers: [u32; 4], stack: u32) -> Args {
        Args {
            registers,
            next_register: 0,
            stack,
            stack_start: stack,
        }
    }

    /// Reads a 64-bit value from the next two consecutive words (Apple APCS packing rule).
    fn packed_u64(&mut self) -> u64 {
        let low = self.u32();
        let high = self.u32();
        u64::from(low) | (u64::from(high) << 32)
    }
}

/// Source of 32-bit-ABI arguments: either live call registers or a guest `va_list`.
pub trait ArgSource {
    fn u32(&mut self) -> u32;
    fn u64(&mut self) -> u64;
    fn i32(&mut self) -> i32 {
        self.u32() as i32
    }
    fn i64(&mut self) -> i64 {
        self.u64() as i64
    }
    fn f64(&mut self) -> f64 {
        f64::from_bits(self.u64())
    }
    fn f32(&mut self) -> f32 {
        f32::from_bits(self.u32())
    }
}

impl ArgSource for Args {
    fn u32(&mut self) -> u32 {
        if self.next_register < 4 {
            self.next_register += 1;
            return self.registers[self.next_register - 1];
        }
        let value = mem().read_u32(self.stack);
        self.stack += 4;
        value
    }

    fn u64(&mut self) -> u64 {
        if packed_pairs() {
            return self.packed_u64();
        }
        if self.next_register < 4 {
            self.next_register = (self.next_register + 1) & !1;
        }
        if self.next_register < 4 {
            let low = self.registers[self.next_register] as u64;
            let high = self.registers[self.next_register + 1] as u64;
            self.next_register += 2;
            return low | (high << 32);
        }
        self.next_register = 4;
        // A 64-bit value sits at the next multiple of 8 bytes from where the stacked arguments
        // start. Compiled code counts from the caller's stack pointer, which iPhone code keeps only
        // 4-byte aligned (Apple's rule), so rounding the address itself would be 4 bytes off there.
        let used = self.stack.wrapping_sub(self.stack_start);
        self.stack = self.stack_start.wrapping_add((used + 7) & !7);
        let value = mem().read_u64(self.stack);
        self.stack += 8;
        value
    }
}

/// Guest `va_list` cursor (on ARM32, a pointer into the caller's argument area).
pub struct VaList {
    pub pointer: u32,
}

impl ArgSource for VaList {
    fn u32(&mut self) -> u32 {
        let value = mem().read_u32(self.pointer);
        self.pointer += 4;
        value
    }

    fn u64(&mut self) -> u64 {
        if !packed_pairs() {
            self.pointer = (self.pointer + 7) & !7;
        }
        let value = mem().read_u64(self.pointer);
        self.pointer += 8;
        value
    }
}

/// One argument for a host-to-guest function call.
#[derive(Clone, Copy)]
pub enum Arg {
    /// 32-bit word: int, pointer, softfp float bits, or bool.
    Word(u32),
    /// 64-bit value: long long or double bits.
    Pair(u64),
}

/// Calls guest code at `address` (bit 0 = Thumb) with 32-bit word arguments.
pub fn call_guest(uc: &mut Uc, address: u32, args: &[u32]) -> Result<u64, String> {
    let words: Vec<Arg> = args.iter().map(|&word| Arg::Word(word)).collect();
    call_guest_with(uc, address, &words)
}

/// Calls guest code at `address` with arguments laid out by ARM32 softfp rules.
///
/// Safe to call recursively from inside a phone-function handler; outer CPU state is saved.
pub fn call_guest_with(uc: &mut Uc, address: u32, args: &[Arg]) -> Result<u64, String> {
    if let Some(fault) = &uc.get_data().fault {
        return Err(fault.clone());
    }
    let depth = uc.get_data().depth;
    if depth >= MAX_DEPTH {
        return Err("guest calls nested too deeply".into());
    }
    let packed = packed_pairs();
    let _rules = GuestRules::enter();
    if crate::translator::enabled() && (depth == 0 || live_native(uc).is_some() || parallel()) {
        return call_guest_native(uc, address, args, packed, depth);
    }
    let saved = if depth > 0 {
        let mut context = uc.context_alloc().map_err(|error| format!("{error:?}"))?;
        uc.context_save(&mut context).map_err(|error| format!("{error:?}"))?;
        Some(context)
    } else {
        None
    };

    let (registers, stack_words) = lay_out_arguments(args, packed);
    let mut sp = if depth > 0 {
        (uc.reg_read(RegisterARM::SP).unwrap() as u32 - 256) & !7
    } else {
        uc.get_data().stack_top - 64
    };
    sp = (sp - stack_words.len() as u32 * 4) & !7;
    let guest_memory = mem();
    for (i, value) in stack_words.iter().enumerate() {
        guest_memory.write_u32(sp + i as u32 * 4, *value);
    }
    let register_ids = [RegisterARM::R0, RegisterARM::R1, RegisterARM::R2, RegisterARM::R3];
    for (i, value) in registers.iter().enumerate() {
        uc.reg_write(register_ids[i], *value as u64).unwrap();
    }
    let trap = trap_address(depth);
    uc.reg_write(RegisterARM::SP, sp as u64).unwrap();
    uc.reg_write(RegisterARM::LR, trap as u64).unwrap();

    uc.get_data_mut().depth = depth + 1;
    sync_unicorn_code(uc);
    let was_in_guest = uc.get_data().runner.state.load(Ordering::SeqCst) == IN_GUEST;
    let outer_snapshot = suspension::enabled().then(|| uc.get_data().runner.suspension.saved());
    if suspension::enabled() {
        park_registers(uc, address);
    }
    let mut start = address;
    let result = loop {
        enter_guest(uc);
        let previous = unicorn_run_started(uc.get_handle() as usize);
        let result = uc.emu_start(start as u64, trap as u64, 0, 0);
        unicorn_run_ended(previous);
        let pc = uc.pc_read().unwrap() as u32;
        let (fault, exit) = (uc.get_data().fault.is_some(), uc.get_data().exit_code.is_some());
        if result.is_ok() && pc != trap && !fault && !exit {
            let thumb = (uc.reg_read(RegisterARM::CPSR).unwrap() as u32 >> 5) & 1;
            start = pc | thumb;
            if parallel() {
                super::parallel::check_in(uc, start);
            } else {
                share_gil(uc, start);
            }
            continue;
        }
        break result;
    };
    if let Some(snapshot) = outer_snapshot {
        if depth > 0 {
            uc.get_data().runner.suspension.restore(snapshot);
        }
    }
    if !was_in_guest {
        leave_guest(uc);
    }
    uc.get_data_mut().depth = depth;

    let pc = uc.pc_read().unwrap() as u32;
    let result_low = uc.reg_read(RegisterARM::R0).unwrap();
    let result_high = uc.reg_read(RegisterARM::R1).unwrap();
    let registers = if result.is_err() {
        use RegisterARM::*;
        let names = [R0, R1, R2, R3, R4, R5, R6, R7, R8, R9, R10, R11, R12, SP, LR];
        names
            .iter()
            .enumerate()
            .map(|(i, &name)| format!("r{i}={:#x}", uc.reg_read(name).unwrap_or(0)))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        String::new()
    };
    if let Some(context) = saved {
        uc.context_restore(&context).map_err(|error| format!("{error:?}"))?;
        clear_exclusive(uc);
    }
    let logical_tls = uc.get_data().identity.tls_pointer.load(Ordering::Acquire);
    if logical_tls != crate::android::system_calls::threads::TLS_UNSET {
        let _ = uc.reg_write(RegisterARM::C13_C0_3, logical_tls);
    }
    if let Some(fault) = &uc.get_data().fault {
        return Err(fault.clone());
    }
    if let Some(code) = uc.get_data().exit_code {
        return Err(format!("guest called exit({code})"));
    }
    if let Err(error) = result {
        let message = format!("CPU stopped with {error:?} at pc {pc:#010x}; {registers}");
        uc.get_data_mut().fault = Some(message.clone());
        return Err(message);
    }
    if pc != trap {
        return Err(format!("guest stopped at {pc:#010x} instead of returning"));
    }
    Ok(result_low | (result_high << 32))
}

/// Starts a program on the translator with explicit r0-r12 and sp registers until the return trap.
///
/// Runs only at depth 0 on the translator; returns `r0 | (r1 << 32)` on normal return.
pub fn start_guest(uc: &mut Uc, pc: u32, registers: &[u32; 13], sp: u32) -> Result<u64, String> {
    if !crate::translator::enabled() {
        return Err("the translator is off (not ARM64, or ARM32_ENGINE=unicorn)".into());
    }
    if uc.get_data().depth != 0 {
        return Err("start_guest only runs a program's first call".into());
    }
    let tls = current_tls_pointer(uc);
    if uc.get_data().native.is_none() {
        let flag = attention_flag_address(uc);
        uc.get_data_mut().native = Some(Box::new(crate::translator::Native::new(tls, flag)));
    } else {
        uc.get_data_mut().native.as_mut().unwrap().state.tls = tls;
    }
    let trap = trap_address(0);
    let native = uc.get_data_mut().native.as_mut().unwrap();
    native.state.r[..13].copy_from_slice(registers);
    native.state.r[SP] = sp;
    native.state.r[LR] = trap;
    native.state.clear_exclusive();
    native.active = true;
    uc.get_data_mut().depth = 1;
    if suspension::enabled() {
        park_registers(uc, pc);
    }
    enter_guest(uc);
    let result = crate::translator::run(uc, pc, trap);
    uc.get_data_mut().depth = 0;
    let native = uc.get_data_mut().native.as_mut().unwrap();
    let (result_low, result_high) = (native.state.r[0] as u64, native.state.r[1] as u64);
    native.active = false;
    if parallel() {
        uc.get_data().runner.parked_valid.store(false, Ordering::Relaxed);
    }
    leave_guest(uc);
    if let Err(error) = result {
        if uc.get_data().fault.is_none() {
            uc.get_data_mut().fault = Some(error.clone());
        }
        return Err(error);
    }
    Ok(result_low | (result_high << 32))
}

/// Computes `r0-r3` and stack words for a softfp call (`packed = true` selects Apple APCS packing).
pub fn lay_out_arguments(args: &[Arg], packed: bool) -> ([u32; 4], Vec<u32>) {
    let mut registers = [0u32; 4];
    let mut next_register = 0usize;
    let mut stack_words: Vec<u32> = Vec::new();
    for arg in args {
        if let (Arg::Pair(value), true) = (*arg, packed) {
            for word in [value as u32, (value >> 32) as u32] {
                if next_register < 4 {
                    registers[next_register] = word;
                    next_register += 1;
                } else {
                    stack_words.push(word);
                }
            }
            continue;
        }
        match *arg {
            Arg::Word(value) => {
                if next_register < 4 {
                    registers[next_register] = value;
                    next_register += 1;
                } else {
                    stack_words.push(value);
                }
            }
            Arg::Pair(value) => {
                next_register = (next_register + 1) & !1;
                if next_register < 4 {
                    registers[next_register] = value as u32;
                    registers[next_register + 1] = (value >> 32) as u32;
                    next_register += 2;
                } else {
                    next_register = 4;
                    if stack_words.len() % 2 == 1 {
                        stack_words.push(0);
                    }
                    stack_words.push(value as u32);
                    stack_words.push((value >> 32) as u32);
                }
            }
        }
    }
    (registers, stack_words)
}

fn current_tls_pointer(uc: &Uc) -> u32 {
    let raw = uc.get_data().identity.tls_pointer.load(Ordering::Acquire);
    if raw != crate::android::system_calls::threads::TLS_UNSET {
        raw as u32
    } else {
        uc.get_data().runner.tls_pointer.load(Ordering::Acquire)
    }
}

fn call_guest_native(uc: &mut Uc, address: u32, args: &[Arg], packed: bool, depth: u32) -> Result<u64, String> {
    let tls = current_tls_pointer(uc);
    if uc.get_data().native.is_none() {
        let flag = attention_flag_address(uc);
        uc.get_data_mut().native = Some(Box::new(crate::translator::Native::new(tls, flag)));
    } else {
        uc.get_data_mut().native.as_mut().unwrap().state.tls = tls;
    }
    let was_in_guest =
        (parallel() || suspension::enabled()) && uc.get_data().runner.state.load(Ordering::SeqCst) == IN_GUEST;
    let outer_snapshot = suspension::enabled().then(|| uc.get_data().runner.suspension.saved());
    enter_guest(uc);
    let outer_parked: Option<[u32; 16]> = (parallel() && depth > 0)
        .then(|| std::array::from_fn(|i| uc.get_data().runner.parked[i].load(Ordering::Relaxed)));
    let unicorn_live = depth > 0 && !uc.get_data().native.as_ref().unwrap().active;
    let unicorn_saved = if unicorn_live {
        let saved = uc
            .context_alloc()
            .and_then(|mut context| uc.context_save(&mut context).map(|_| context));
        match saved {
            Ok(context) => Some(context),
            Err(error) => {
                if !was_in_guest {
                    leave_guest(uc);
                }
                return Err(format!("{error:?}"));
            }
        }
    } else {
        None
    };
    if unicorn_live {
        crate::translator::seed_from_unicorn(uc);
    }
    let (registers, stack_words) = lay_out_arguments(args, packed);
    let stack_top = uc.get_data().stack_top;
    let native = uc.get_data_mut().native.as_mut().unwrap();
    let was_active = native.active;
    let saved = native.state;
    let mut sp = if was_active || unicorn_live {
        (native.state.r[SP] - 256) & !7
    } else {
        stack_top - 64
    };
    sp = (sp - stack_words.len() as u32 * 4) & !7;
    let guest_memory = mem();
    for (i, value) in stack_words.iter().enumerate() {
        guest_memory.write_u32(sp + i as u32 * 4, *value);
    }
    let trap = trap_address(depth);
    native.state.r[..4].copy_from_slice(&registers);
    native.state.r[SP] = sp;
    native.state.r[LR] = trap;
    native.active = true;

    uc.get_data_mut().depth = depth + 1;
    if suspension::enabled() {
        park_registers(uc, address);
    }
    let result = crate::translator::run(uc, address, trap);
    uc.get_data_mut().depth = depth;

    let logical_tls = uc.get_data().identity.tls_pointer.load(Ordering::Acquire);
    let native = uc.get_data_mut().native.as_mut().unwrap();
    let (result_low, result_high) = (native.state.r[0] as u64, native.state.r[1] as u64);
    if was_active {
        native.state = saved;
        if logical_tls != crate::android::system_calls::threads::TLS_UNSET {
            native.state.tls = logical_tls as u32;
        }
        native.state.clear_exclusive();
    } else {
        native.active = false;
    }
    if let Some(context) = unicorn_saved {
        let _ = uc.context_restore(&context);
        clear_exclusive(uc);
    }
    if logical_tls != crate::android::system_calls::threads::TLS_UNSET {
        let _ = uc.reg_write(RegisterARM::C13_C0_3, logical_tls);
    }
    if parallel() {
        let runner = &uc.get_data().runner;
        match outer_parked {
            Some(parked) => {
                for (slot, value) in runner.parked.iter().zip(parked) {
                    slot.store(value, Ordering::Relaxed);
                }
            }
            None => runner.parked_valid.store(false, Ordering::Relaxed),
        }
    }
    if let Some(snapshot) = outer_snapshot {
        if depth > 0 {
            uc.get_data().runner.suspension.restore(snapshot);
        }
    }
    if was_in_guest {
        enter_guest(uc);
    } else {
        leave_guest(uc);
    }
    if let Err(error) = result {
        if uc.get_data().fault.is_none() {
            uc.get_data_mut().fault = Some(error.clone());
        }
        return Err(error);
    }
    Ok(result_low | (result_high << 32))
}
