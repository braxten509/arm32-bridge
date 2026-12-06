//! Thumb and Thumb-2 block translator, fast lanes, IT blocks, and host feature probes.
//!
//! Used by `super::engine` to translate Thumb-2 and ARM blocks into ARM64 code and build
//! fast lanes for light functions and message sends. Uses `super::emit`, `crate::engine::{log, memory, runtime}`,
//! and child modules (`arm`, `neon`, `vfp`, `thumb_alu`, `thumb_decode_*`, `thumb_memory`, `thumb_multiply`).
//!
//! Translated code must not disturb guest flags (host NZCV) unless the guest instruction sets
//! them, so internal control flow uses `cbz`/`cbnz`/`tbz` instead of flag-setting compares.
//!
//! Main parts, in order: child modules and constants, exit and fast-lane emitters, `Translator`
//! state and `Block` loop, branch and IT-block helpers, host feature probes, and copy tests.

use super::emit::{cond, shift, Asm, Reg, ZR};
use super::{exit, host, offsets};
use crate::engine::log;
use crate::engine::memory::GuestMem;
use crate::engine::runtime;

#[path = "arm.rs"]
mod arm;
#[cfg(test)]
#[path = "arm64_test_runner.rs"]
mod arm64_test_runner;
#[path = "arm_memory.rs"]
mod arm_memory;
#[path = "neon.rs"]
mod neon;
#[path = "neon_operations.rs"]
mod neon_operations;
#[cfg(test)]
#[path = "neon_tests.rs"]
mod neon_tests;
#[path = "parallel_math.rs"]
mod parallel_math;
#[cfg(test)]
#[path = "parallel_math_tests.rs"]
mod parallel_math_tests;
#[path = "thumb_alu.rs"]
mod thumb_alu;
#[path = "thumb_decode_narrow.rs"]
mod thumb_decode_narrow;
#[path = "thumb_decode_wide.rs"]
mod thumb_decode_wide;
#[path = "thumb_memory.rs"]
mod thumb_memory;
#[path = "thumb_multiply.rs"]
mod thumb_multiply;
#[path = "vfp.rs"]
mod vfp;

pub use arm::{translate as translate_arm, translate_copy as translate_arm_copy};
use thumb_alu::{expand_immediate, sign_extend};

const MAX_INSTRUCTIONS: u32 = 64;

// Scratch registers (never guest registers).
const SCRATCH_0: Reg = 16;
const SCRATCH_1: Reg = 17;
const SCRATCH_2: Reg = 24;
const SCRATCH_3: Reg = 25;
const SCRATCH_4: Reg = 26;
const SCRATCH_5: Reg = 27;
const SCRATCH_6: Reg = 28;

const PC: u32 = 15;
const LR: u32 = 14;
const SP: u32 = 13;

/// The second operand of a data-processing op.
#[derive(Clone, Copy)]
enum Operand {
    /// A host register.
    Reg(Reg),
    /// A host register shifted by a constant 1-31 (LSL LSR ASR ROR); no shifter carry wanted.
    Shifted(Reg, u32, u32),
    /// A constant.
    Imm(u32),
}

#[derive(PartialEq)]
enum Flow {
    Next,
    /// The block ended (an unconditional branch was emitted).
    End,
}

type Result<T> = std::result::Result<T, ()>;

struct Translator {
    emitter: Asm,
    mem: GuestMem,
    /// Address of the instruction being translated.
    pc: u32,
    /// Its size in bytes (2 or 4).
    size: u32,
    /// Instructions translated so far.
    count: u32,
    /// Inside an IT block (16-bit instructions do not set flags there).
    in_it: bool,
    /// Thumb (true) or ARM (false) code.
    thumb: bool,
    /// Host FPCR is in NEON's standard mode (see neon.rs); blocks start in the guest's FPSCR mode.
    neon_fp: bool,
    /// Instructions are read from this copy of guest memory from `copy_start`
    /// on (see `translate_copy`); `read_outside` notes a read past it.
    copy: Vec<u8>,
    copy_start: u32,
    read_outside: bool,
}

/// A translated block: code, the guest address just past its last
/// instruction, and its exits to fixed guest addresses (see `Asm::links`).
pub struct Block {
    pub code: Vec<u32>,
    pub end: u32,
    pub links: Vec<(usize, u32)>,
}

/// Ends a block: continue at `pc` (bit 0 = Thumb) for `reason`.
pub fn emit_exit(emitter: &mut Asm, pc: u32, reason: u32) {
    if reason == exit::JUMP && !emitter.no_link {
        // While another guest thread waits for its turn, leave through the
        // dispatcher instead of jumping straight on (runtime::PREEMPT). Only
        // exits to an address at or below this block's start check: every loop
        // of linked blocks has one (the exit into its lowest block), so a
        // waiting thread, a stopped world or a signal still gets its turn
        // within one pass (computed jumps always check).
        let unlinked = emitter.label();
        restore_vfp_mode(emitter);
        if pc & !1 <= emitter.block_start {
            preempt_check(emitter, unlinked);
        }
        // Becomes `b <block>` once the block at `pc` is translated (engine.rs).
        emitter.links.push((emitter.len(), pc));
        emitter.nop();
        emitter.bind(unlinked);
    }
    emitter.mov_w_imm(host::EXIT_PC, pc);
    emitter.mov_w_imm(host::EXIT_REASON, reason);
    emitter.br(host::EXIT_STUB);
}

/// Builds a fast lane for a light phone function in stub slot `index` at `pc`.
///
/// Saves guest registers, NZCV, and q0-q15 in `CpuState`, calls `call(index)`,
/// reloads them (r0/r1 hold the result), and jumps straight to the return
/// address.
///
/// If `call` returns 0 (declined), execution leaves through the dispatcher at
/// `pc` to run the full stub path. Host code runs in the guest's FPCR mode
/// because light functions do no floating-point math.
pub fn light_lane(pc: u32, index: u32, call: usize) -> Vec<u32> {
    let mut emitter = Asm::new();
    for pair in 0..7 {
        emitter.stp_w_off(pair * 2, pair * 2 + 1, host::STATE, offsets::REGS + pair * 8);
    }
    emitter.store_w_off(LR, host::STATE, offsets::REGS + LR * 4);
    emitter.mrs_nzcv(SCRATCH_0);
    emitter.store_x_off(SCRATCH_0, host::STATE, offsets::NZCV);
    for pair in 0..8 {
        emitter.stp_quad_off(pair * 2, pair * 2 + 1, host::STATE, offsets::VECTORS + pair * 32);
    }
    emitter.mov_w_imm(0, index);
    emitter.mov_x_imm(SCRATCH_0, call as u64);
    emitter.blr(SCRATCH_0);
    emitter.mov_w(SCRATCH_2, 0); // SCRATCH_2 is callee-saved
    for pair in 0..8 {
        emitter.ldp_quad_off(pair * 2, pair * 2 + 1, host::STATE, offsets::VECTORS + pair * 32);
    }
    emitter.ldr_x_off(SCRATCH_0, host::STATE, offsets::NZCV);
    emitter.msr_nzcv(SCRATCH_0);
    for pair in 0..7 {
        emitter.ldp_w_off(pair * 2, pair * 2 + 1, host::STATE, offsets::REGS + pair * 8);
    }
    emitter.ldr_w_off(LR, host::STATE, offsets::REGS + LR * 4);
    let slow = emitter.label();
    emitter.cbz_w_to(SCRATCH_2, slow);
    emit_exit_to(&mut emitter, LR);
    emitter.bind(slow);
    emitter.mov_w_imm(host::EXIT_PC, pc);
    emitter.mov_w_imm(host::EXIT_REASON, exit::JUMP);
    emitter.br(host::EXIT_STUB);
    emitter.finish();
    emitter.code
}

/// Builds a fast lane for a cached message-sending stub at `pc`.
///
/// Nil receivers and `(class, selector)` misses fall back through the
/// dispatcher. A hit in the table pointer at `table` jumps straight to the
/// cached guest method while leaving every guest register and flag intact.
pub fn send_lane(pc: u32, table: usize) -> Vec<u32> {
    let mut emitter = Asm::new();
    let slow = emitter.label();
    emitter.cbz_w_to(0, slow);
    emitter.ldr_w_uxtw(SCRATCH_3, host::MEMORY, 0); // the receiver's class
                                                    // slot_of: (class >> 3 ^ sel >> 2) & mask, 16 bytes a slot.
    emitter.lsr_w_imm(SCRATCH_4, SCRATCH_3, 3);
    emitter.eor_w(SCRATCH_4, SCRATCH_4, 1, shift::LSR, 2);
    emitter.and_w_imm(SCRATCH_4, SCRATCH_4, (1 << super::send_cache::BITS) - 1, SCRATCH_5);
    emitter.mov_x_imm(SCRATCH_5, table as u64);
    emitter.ldr_x_off(SCRATCH_5, SCRATCH_5, 0);
    emitter.add_x_lsl(SCRATCH_5, SCRATCH_5, SCRATCH_4, 4);
    // No compares: the guest flags live in NZCV.
    emitter.ldr_w_off(SCRATCH_6, SCRATCH_5, 0);
    emitter.eor_w(SCRATCH_6, SCRATCH_6, SCRATCH_3, shift::LSL, 0);
    emitter.cbnz_w_to(SCRATCH_6, slow);
    emitter.ldr_w_off(SCRATCH_6, SCRATCH_5, 4);
    emitter.eor_w(SCRATCH_6, SCRATCH_6, 1, shift::LSL, 0);
    emitter.cbnz_w_to(SCRATCH_6, slow);
    emitter.ldr_w_off(SCRATCH_3, SCRATCH_5, 8);
    emitter.cbz_w_to(SCRATCH_3, slow);
    emit_exit_to(&mut emitter, SCRATCH_3);
    emitter.bind(slow);
    emitter.mov_w_imm(host::EXIT_PC, pc);
    emitter.mov_w_imm(host::EXIT_REASON, exit::JUMP);
    emitter.br(host::EXIT_STUB);
    emitter.finish();
    emitter.code
}

/// Translates the block starting at `start` (a Thumb address without bit 0).
pub fn translate(mem: GuestMem, start: u32) -> Block {
    translate_copy(mem, start, Vec::new()).0
}

/// Like `translate`, reading instructions from `copy` (guest bytes from
/// `start` on) instead of guest memory, so the block is made from exactly
/// those bytes even if another thread rewrites them meanwhile. Also returns
/// the copy and whether an instruction was read past its end.
pub fn translate_copy(mem: GuestMem, start: u32, copy: Vec<u8>) -> (Block, Vec<u8>, bool) {
    let mut translator = Translator::new(mem, start, true, copy);
    translator.emitter.block_start = start;
    if let Some(word) = fence_prefix() {
        translator.emitter.emit(word);
    }
    let end;
    loop {
        if translator.count >= MAX_INSTRUCTIONS {
            emit_exit(&mut translator.emitter, translator.pc | 1, exit::JUMP);
            end = translator.pc;
            break;
        }
        let checkpoint = translator.emitter.checkpoint();
        let first = translator.fetch_u16(translator.pc) as u32;
        if first & 0xFF00 == 0xBF00 && first & 0xF != 0 {
            // IT: translate the whole block or fall back for all of it.
            match translator.it_block(first) {
                Ok(Flow::Next) => continue,
                Ok(Flow::End) => {
                    end = translator.pc;
                    break;
                }
                Err(instructions) => {
                    translator.emitter.rollback(checkpoint);
                    emit_exit(
                        &mut translator.emitter,
                        translator.pc | 1,
                        exit::FALLBACK | ((instructions + 1) << 8),
                    );
                    end = translator.pc;
                    break;
                }
            }
        }
        match translator.instruction(cond::AL) {
            Ok(Flow::Next) => {
                translator.pc += translator.size;
                translator.count += 1;
            }
            Ok(Flow::End) => {
                end = translator.pc + translator.size;
                break;
            }
            Err(()) => {
                translator.emitter.rollback(checkpoint);
                emit_exit(&mut translator.emitter, translator.pc | 1, exit::FALLBACK | (1 << 8));
                end = translator.pc;
                break;
            }
        }
    }
    translator.emitter.finish();
    (
        Block {
            code: translator.emitter.code,
            end,
            links: translator.emitter.links,
        },
        translator.copy,
        translator.read_outside,
    )
}

/// Whether the host has ARMv8.1 atomics (CASAL/SWPAL). Without them (or with
/// ARM32_LSE=0 / debug.arm32bridge.lse=0) exclusives use LDAXR/STLXR loops.
/// ARM32_FORCE_FALLBACK_SYNC=1 / debug.arm32bridge.fallback_sync=1 (testing):
/// exclusives and SWP always run in Unicorn, so its atomic path is exercised.
pub fn force_sync_fallback() -> bool {
    static FORCE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FORCE.get_or_init(|| {
        let setting = std::env::var("ARM32_FORCE_FALLBACK_SYNC")
            .ok()
            .or_else(|| super::property("debug.arm32bridge.fallback_sync"));
        setting.as_deref() == Some("1")
    })
}

/// Optional host barrier emitted at the start of every translated block.
///
/// Defaults to `dmb ishst` when parallel guest threads are enabled. Card Wars
/// (Mono) corrupted its allocator about 1 in 8 launches without it and 0 in 48
/// with it (see docs/debugging.md, "OPEN: root cause behind the light barrier").
///
/// Overridden by `ARM32_FENCE` / `debug.arm32bridge.fence`: `"off"`, `"1"`
/// (`dmb ish`), `"ld"` (`dmb ishld`), `"st"` (`dmb ishst`), or `"nop"`.
pub(super) fn fence_prefix() -> Option<u32> {
    static FENCE: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *FENCE.get_or_init(|| {
        let setting = std::env::var("ARM32_FENCE")
            .ok()
            .or_else(|| super::property("debug.arm32bridge.fence"));
        let prefix = match setting.as_deref().filter(|value| !value.is_empty()) {
            Some("off") => None,
            Some("1") => Some(0xD503_3BBF),
            Some("ld") => Some(0xD503_39BF),
            Some("st") => Some(0xD503_3ABF),
            Some("nop") => Some(0xD503_201F),
            _ if runtime::parallel() => Some(0xD503_3ABF),
            _ => None,
        };
        log::line(&format!(
            "[bridge] block start prefix: {}",
            match prefix {
                Some(0xD503_3BBF) => "dmb ish",
                Some(0xD503_39BF) => "dmb ishld",
                Some(0xD503_3ABF) => "dmb ishst",
                Some(_) => "nop",
                None => "none",
            }
        ));
        prefix
    })
}

/// The ARMv6-style CP15 barriers, still used by code built for old CPUs:
/// MCR p15, 0, Rt, c7, c10, 4 (DSB), c7, c10, 5 (DMB), c7, c5, 4 (ISB).
/// Returns the `barrier` kind. The same encoding in ARM (condition AL) and Thumb.
fn cp15_barrier(word: u32) -> Option<u32> {
    match word & 0xFFFF_0FFF {
        0xEE07_0F9A => Some(4),
        0xEE07_0FBA => Some(5),
        0xEE07_0F95 => Some(6),
        _ => None,
    }
}

/// Whether the host has FlagM (RMIF sets single flags: N/Z updates that keep
/// C and V take 3 instructions instead of 6). ARM32_FLAGM=0 /
/// debug.arm32bridge.flagm=0 (testing): the plain sequence.
fn use_flagm() -> bool {
    static FLAGM: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FLAGM.get_or_init(|| {
        #[cfg(target_arch = "aarch64")]
        let present = std::arch::is_aarch64_feature_detected!("flagm");
        #[cfg(not(target_arch = "aarch64"))]
        let present = false;
        let setting = std::env::var("ARM32_FLAGM")
            .ok()
            .or_else(|| super::property("debug.arm32bridge.flagm"));
        let used = present && setting.as_deref() != Some("0");
        log::line(&format!(
            "[bridge] N/Z flag updates: {}",
            if used { "rmif (FlagM)" } else { "plain" }
        ));
        used
    })
}

fn use_lse() -> bool {
    static LSE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *LSE.get_or_init(|| {
        #[cfg(target_arch = "aarch64")]
        let present = std::arch::is_aarch64_feature_detected!("lse");
        #[cfg(not(target_arch = "aarch64"))]
        let present = false;
        let setting = std::env::var("ARM32_LSE")
            .ok()
            .or_else(|| super::property("debug.arm32bridge.lse"));
        present && setting.as_deref() != Some("0")
    })
}

/// Puts host FPCR back in the guest's VFP mode before a linked exit from NEON mode (uses SCRATCH_0, SCRATCH_1).
fn restore_vfp_mode(emitter: &mut Asm) {
    if emitter.vfp_restore {
        emitter.ldr_w_off(SCRATCH_0, host::STATE, offsets::FPSCR);
        emitter.and_w_imm(SCRATCH_0, SCRATCH_0, super::FPSCR_CONTROL, SCRATCH_1);
        emitter.msr_fpcr(SCRATCH_0);
    }
}

/// Branches to `to` when the shared preempt flag is set (uses SCRATCH_0; flags untouched).
fn preempt_check(emitter: &mut Asm, to: super::emit::Label) {
    emitter.ldr_w_off(SCRATCH_0, host::PREEMPT_FLAG, 0);
    emitter.cbnz_w_to(SCRATCH_0, to);
}

/// Ends a block: continue at the address in `target` (bit 0 = Thumb; never
/// SCRATCH_0-SCRATCH_2). With linking on, the jump table (`engine.rs`) is tried
/// first; a miss goes to the dispatcher, which fills the table.
fn emit_exit_to(emitter: &mut Asm, target: Reg) {
    let table = super::engine::jump_table();
    if table != 0 && !emitter.no_link {
        let miss = emitter.label();
        restore_vfp_mode(emitter);
        preempt_check(emitter, miss);
        // One 64-bit entry: (code - table) << 32 | guest pc; the table is at the start of code memory.
        emitter.ubfx_w(SCRATCH_1, target, 1, super::engine::JUMP_TABLE_BITS);
        emitter.ldr_x_lsl3(SCRATCH_1, host::JUMP_TABLE, SCRATCH_1);
        emitter.eor_w(SCRATCH_2, SCRATCH_1, target, shift::LSL, 0); // no compare: the guest flags live in NZCV
        emitter.cbnz_w_to(SCRATCH_2, miss);
        emitter.add_x_asr(SCRATCH_0, host::JUMP_TABLE, SCRATCH_1, 32);
        emitter.br(SCRATCH_0);
        emitter.bind(miss);
    }
    emitter.mov_w(host::EXIT_PC, target);
    emitter.mov_w_imm(host::EXIT_REASON, exit::JUMP);
    emitter.br(host::EXIT_STUB);
}

impl Translator {
    fn new(mem: GuestMem, start: u32, thumb: bool, copy: Vec<u8>) -> Translator {
        let size = if thumb { 2 } else { 4 };
        Translator {
            emitter: Asm::new(),
            mem,
            pc: start,
            size,
            count: 0,
            in_it: false,
            thumb,
            neon_fp: false,
            copy,
            copy_start: start,
            read_outside: false,
        }
    }

    fn copied(&self, address: u32, length: usize) -> Option<&[u8]> {
        let offset = address.wrapping_sub(self.copy_start) as usize;
        self.copy.get(offset..offset.checked_add(length)?)
    }

    /// An instruction halfword or word (from the copy when it holds it).
    fn fetch_u16(&mut self, address: u32) -> u16 {
        match self.copied(address, 2) {
            Some(bytes) => u16::from_le_bytes([bytes[0], bytes[1]]),
            None => {
                self.read_outside = true;
                self.mem.read_u16(address)
            }
        }
    }

    pub(super) fn fetch_u32(&mut self, address: u32) -> u32 {
        match self.copied(address, 4) {
            Some(bytes) => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            None => {
                self.read_outside = true;
                self.mem.read_u32(address)
            }
        }
    }

    fn next_pc(&self) -> u32 {
        self.pc + self.size
    }

    /// The value r15 reads as: this instruction + 4 (Thumb) or + 8 (ARM).
    fn pc_value(&self) -> u32 {
        self.pc + if self.thumb { 4 } else { 8 }
    }

    /// Bit 0 of an address in this instruction set.
    fn mode_bit(&self) -> u32 {
        self.thumb as u32
    }

    /// A host register holding guest register `reg` (r15 is materialised in `scratch`).
    fn read(&mut self, reg: u32, scratch: Reg) -> Reg {
        if reg == PC {
            self.emitter.mov_w_imm(scratch, self.pc_value());
            scratch
        } else {
            reg
        }
    }

    fn branch(&mut self, target: u32, condition: u32, thumb: bool) -> Flow {
        let destination = if thumb { target | 1 } else { target & !3 };
        if condition == cond::AL {
            emit_exit(&mut self.emitter, destination, exit::JUMP);
            Flow::End
        } else {
            let skip = self.emitter.label();
            self.emitter.branch_cond_to(cond::invert(condition), skip);
            emit_exit(&mut self.emitter, destination, exit::JUMP);
            self.emitter.bind(skip);
            // Not taken: the block ends here too, continuing after the branch.
            let next = self.next_pc() | self.mode_bit();
            emit_exit(&mut self.emitter, next, exit::JUMP);
            Flow::End
        }
    }

    /// Translates `IT` and its instructions. `Err(count)` = fall back for the IT
    /// instruction and its `count` instructions.
    fn it_block(&mut self, it: u32) -> std::result::Result<Flow, u32> {
        let first = (it >> 4) & 0xF;
        let mask = it & 0xF;
        let length = 4 - mask.trailing_zeros();
        let mut conditions = vec![first];
        for i in 1..length {
            let bit = (mask >> (4 - i)) & 1;
            conditions.push((first & !1) | bit);
        }
        let it_pc = self.pc;
        let it_count = self.count;
        self.pc += 2;
        self.count += 1;
        self.in_it = true;
        let mut ended = false;
        for (i, &condition) in conditions.iter().enumerate() {
            let first_half = self.fetch_u16(self.pc) as u32;
            if first_half & 0xFF00 == 0xBF00 && first_half & 0xF != 0 {
                break; // nested IT: invalid
            }
            let skip = self.emitter.label();
            if condition != cond::AL {
                self.emitter.branch_cond_to(cond::invert(condition), skip);
            }
            let fp_mode = self.neon_fp;
            match self.instruction(cond::AL) {
                Ok(Flow::Next) => {}
                Ok(Flow::End) => {
                    if i + 1 != conditions.len() {
                        self.in_it = false;
                        self.pc = it_pc;
                        self.count = it_count;
                        return Err(length);
                    }
                    ended = true;
                }
                Err(()) => {
                    self.in_it = false;
                    self.pc = it_pc;
                    self.count = it_count;
                    return Err(length);
                }
            }
            self.emitter.bind(skip);
            if self.neon_fp != fp_mode {
                // The mode changed only if the instruction ran.
                let neon = self.neon_fp;
                self.set_fp_mode(neon);
            }
            self.pc += self.size;
            self.count += 1;
        }
        self.in_it = false;
        if ended {
            // The last instruction branched when its condition held; otherwise continue after it.
            emit_exit(&mut self.emitter, self.pc | 1, exit::JUMP);
            return Ok(Flow::End);
        }
        Ok(Flow::Next)
    }

    fn instruction(&mut self, _condition: u32) -> Result<Flow> {
        let first = self.fetch_u16(self.pc) as u32;
        if first >> 11 >= 0b11101 {
            self.size = 4;
            let second = self.fetch_u16(self.pc + 2) as u32;
            self.thumb32(first, second)
        } else {
            self.size = 2;
            self.thumb16(first)
        }
    }
}

#[cfg(test)]
mod copy_tests {
    use crate::engine::memory::{GuestMem, HEAP_BASE};

    fn bytes(words: &[u32], size: usize) -> Vec<u8> {
        words
            .iter()
            .flat_map(|word| word.to_le_bytes()[..size].to_vec())
            .collect()
    }

    /// A block is made from the copy it's given, not from guest memory (another
    /// thread may rewrite that meanwhile); a read past a short copy is noted.
    #[test]
    fn translates_from_the_copy() {
        let mem = GuestMem::reserve();
        let at = HEAP_BASE;
        let arm = |value: u32| bytes(&[0xE3A0_0000 | value, 0xE12F_FF1E], 4); // mov r0, #value; bx lr
        let thumb = |value: u32| bytes(&[0x2000 | value, 0x4770], 2); // movs r0, #value; bx lr
        let wide = |value: u32| bytes(&[0xF240, value, 0x4770], 2); // movw r0, #value (two halves); bx lr
        let it = |value: u32| bytes(&[0x4280, 0xBF08, 0x2000 | value, 0x4770], 2); // cmp r0, r0; it eq; moveq r0, #value; bx lr
        let cases = [
            (false, arm(1), arm(2)),
            (true, thumb(1), thumb(2)),
            (true, wide(1), wide(2)),
            (true, it(1), it(2)),
        ];
        for (thumb_code, one, two) in cases {
            let translate = |copy: Vec<u8>| {
                if thumb_code {
                    super::translate_copy(mem, at, copy)
                } else {
                    super::translate_arm_copy(mem, at, copy)
                }
            };
            mem.write_bytes(at, &two);
            let (from_memory, _, outside) = translate(Vec::new());
            assert!(outside);
            mem.write_bytes(at, &one);
            let (from_copy, copy, outside) = translate(two.clone());
            assert_eq!(from_copy.code, from_memory.code, "{two:02x?}");
            assert_eq!(from_copy.end, at + two.len() as u32);
            assert!(!outside);
            assert_eq!(copy, two);
            // Cut inside the block: in its first instruction (ARM, movw between its
            // two halves) or its second.
            let (_, _, outside) = translate(two[..3].to_vec());
            assert!(outside);
        }
    }
}
