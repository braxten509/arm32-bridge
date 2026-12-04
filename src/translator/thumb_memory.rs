//! Shared memory access, load/store multiple, exclusive atomic, swap, barrier, and APSR helpers.
//!
//! Used by `super::thumb_decode_narrow`, `super::thumb_decode_wide`, `super::arm`, and
//! `super::arm_memory` via methods on `Translator`.
//!
//! Uses `crate::engine::memory`, `crate::translator::{CPSR_FIXED, NO_EXCLUSIVE}`, and
//! `super::{emit_exit, emit_exit_to, exit, force_sync_fallback, host, offsets, shift, use_lse}`.
//!
//! Main parts, in order: single loads/stores, load/store multiple, exclusive monitor ops
//! (`LDREX`/`STREX`/`CLREX`), `MRS`/`MSR` APSR, atomic `SWP`, and memory barriers.

use super::{
    emit_exit, emit_exit_to, exit, force_sync_fallback, host, offsets, shift, use_lse, Flow, Reg, Result, Translator,
};
use super::{PC, SCRATCH_0, SCRATCH_1, SCRATCH_2, SCRATCH_3, SCRATCH_4, SCRATCH_5, SCRATCH_6, SP};
use crate::engine::memory;
use crate::translator::{CPSR_FIXED, NO_EXCLUSIVE};

/// Exclusive loads/stores emulate QEMU's compare-and-swap monitor.
///
/// `LDREX` records the address and loaded value in `CpuState`; `STREX` stores
/// with CAS against that value so another thread's write causes failure (an ABA
/// rewrite is not noticed, unlike hardware monitors). `size`: 0..3 for byte..doubleword.
impl Translator {
    /// Loads (`size` 1/2/4, `signed`) or stores guest register `rt` at the guest address in `address`.
    pub(super) fn access(&mut self, load: bool, size: u32, signed: bool, rt: Reg, address: Reg) {
        let emitter = &mut self.emitter;
        let base = host::MEMORY;
        match (load, size, signed) {
            (true, 4, _) => emitter.ldr_w_uxtw(rt, base, address),
            (true, 2, false) => emitter.ldrh_w_uxtw(rt, base, address),
            (true, 2, true) => emitter.ldrsh_w_uxtw(rt, base, address),
            (true, _, true) => emitter.ldrsb_w_uxtw(rt, base, address),
            (true, _, false) => emitter.ldrb_w_uxtw(rt, base, address),
            (false, 4, _) => emitter.store_w_uxtw(rt, base, address),
            (false, 2, _) => emitter.strh_w_uxtw(rt, base, address),
            (false, _, _) => emitter.strb_w_uxtw(rt, base, address),
        }
    }

    /// A single load/store with offset `offset` (signed), indexing `index`
    /// (true = use the offset address) and `writeback`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn load_store(
        &mut self,
        load: bool,
        size: u32,
        signed: bool,
        rt: u32,
        rn: u32,
        offset: u32,
        index: bool,
        writeback: bool,
    ) -> Result<Flow> {
        if rn == PC && (writeback || !index) {
            return Err(());
        }
        if rn == PC {
            // Literal: the address is a constant (Align(PC, 4) + offset).
            let address = (self.pc_value() & !3).wrapping_add(offset);
            if load && size == 4 && memory::fixed(address) && memory::fixed(address + 3) {
                // A read-only library segment never changes: load it at translation time.
                // Code the game made while running (a JIT, or code in a library's .data)
                // may patch its literals in place (a call target, say) and flush just
                // those 4 bytes, which need not touch this block's range, so there the
                // load stays a real load (below).
                let value = self.mem.read_u32(address);
                if rt == PC {
                    self.emitter.mov_w_imm(SCRATCH_6, value);
                    emit_exit_to(&mut self.emitter, SCRATCH_6);
                    return Ok(Flow::End);
                }
                self.emitter.mov_w_imm(rt, value);
                return Ok(Flow::Next);
            }
            self.emitter.mov_w_imm(SCRATCH_0, address);
            if !load && rt == PC {
                return Err(());
            }
            let target = if rt == PC { SCRATCH_6 } else { rt };
            self.access(load, size, signed, target, SCRATCH_0);
            if rt == PC {
                emit_exit_to(&mut self.emitter, SCRATCH_6);
                return Ok(Flow::End);
            }
            return Ok(Flow::Next);
        }
        let base_reg = rn;
        let address = if index && offset != 0 {
            self.emitter.add_w_any(SCRATCH_0, base_reg, offset, SCRATCH_1);
            SCRATCH_0
        } else {
            base_reg
        };
        if !load && rt == PC {
            return Err(());
        }
        let target = if rt == PC { SCRATCH_6 } else { rt };
        if load && writeback && rt == rn {
            return Err(()); // unpredictable
        }
        self.access(load, size, signed, target, address);
        if writeback {
            self.emitter.add_w_any(base_reg, base_reg, offset, SCRATCH_1);
        }
        if rt == PC {
            if !load || size != 4 {
                return Err(());
            }
            emit_exit_to(&mut self.emitter, SCRATCH_6);
            return Ok(Flow::End);
        }
        Ok(Flow::Next)
    }

    /// LDM/STM: `list` of registers, increment-after (true) or decrement-before.
    pub(super) fn load_store_multiple(
        &mut self,
        load: bool,
        rn: u32,
        list: u32,
        increment: bool,
        writeback: bool,
    ) -> Result<Flow> {
        self.load_store_multiple_at(load, rn, list, increment, !increment, writeback)
    }

    /// LDM/STM in any of the four modes: `up` = increment, `before` = adjust before each access.
    pub(super) fn load_store_multiple_at(
        &mut self,
        load: bool,
        rn: u32,
        list: u32,
        up: bool,
        before: bool,
        writeback: bool,
    ) -> Result<Flow> {
        let count = list.count_ones();
        if count == 0 || rn == PC || (list & (1 << SP) != 0 && load && self.thumb && rn != SP) {
            return Err(()); // Thumb can't load SP with LDM (unpredictable); ARM can (Mono's context restore)
        }
        if !load && list & (1 << PC) != 0 {
            // Only ARM code can store PC (Mono's trampolines push it); it reads as the instruction + 8.
            if self.thumb {
                return Err(());
            }
            let value = self.pc_value();
            self.emitter.mov_w_imm(SCRATCH_6, value);
        }
        let emitter = &mut self.emitter;
        // SCRATCH_0 = lowest address; SCRATCH_1 = host address of it.
        match (up, before) {
            (true, false) => emitter.mov_w(SCRATCH_0, rn),
            (true, true) => emitter.add_w_imm(SCRATCH_0, rn, 4),
            (false, true) => emitter.sub_w_imm(SCRATCH_0, rn, count * 4),
            (false, false) => emitter.sub_w_imm(SCRATCH_0, rn, count * 4 - 4),
        }
        emitter.add_x_uxtw(SCRATCH_1, host::MEMORY, SCRATCH_0);
        let mut offset = 0;
        for reg in 0..16u32 {
            if list & (1 << reg) == 0 {
                continue;
            }
            let target = if reg == PC {
                SCRATCH_6
            } else if reg == rn && load {
                SCRATCH_5
            } else {
                reg
            };
            if load {
                emitter.ldr_w_off(target, SCRATCH_1, offset);
            } else {
                emitter.store_w_off(if reg == PC { SCRATCH_6 } else { reg }, SCRATCH_1, offset);
            }
            offset += 4;
        }
        if writeback && !(load && list & (1 << rn) != 0) {
            if up {
                emitter.add_w_imm(rn, rn, count * 4);
            } else {
                emitter.sub_w_imm(rn, rn, count * 4);
            }
        }
        if load && list & (1 << rn) != 0 {
            emitter.mov_w(rn, SCRATCH_5);
        }
        if load && list & (1 << PC) != 0 {
            emit_exit_to(emitter, SCRATCH_6);
            return Ok(Flow::End);
        }
        Ok(Flow::Next)
    }

    /// SCRATCH_0 = guest address `rn + offset`; an unaligned address leaves through a
    /// fallback (Unicorn raises the alignment fault real hardware raises).
    fn exclusive_address(&mut self, size: u32, rn: Reg, offset: u32) {
        if offset == 0 {
            self.emitter.mov_w(SCRATCH_0, rn);
        } else {
            self.emitter.add_w_any(SCRATCH_0, rn, offset, SCRATCH_1);
        }
        if size > 0 {
            let aligned = self.emitter.label();
            self.emitter.and_w_imm(SCRATCH_4, SCRATCH_0, (1 << size) - 1, SCRATCH_5);
            self.emitter.cbz_w_to(SCRATCH_4, aligned);
            emit_exit(
                &mut self.emitter,
                self.pc | self.thumb as u32,
                exit::FALLBACK | (1 << 8),
            );
            self.emitter.bind(aligned);
        }
    }

    /// LDREX{B,H,D}: `rt2` is only used for doublewords.
    pub(super) fn load_exclusive(&mut self, size: u32, rt: Reg, rt2: Reg, rn: Reg, offset: u32) -> Result<Flow> {
        // Inside an IT block too: the only exit is the alignment fault's, taken when the
        // instruction runs, and the fault ends the block either way.
        if rn == PC || rt == PC || (size == 3 && (rt2 == PC || rt2 == rt)) || force_sync_fallback() {
            return Err(());
        }
        self.exclusive_address(size, rn, offset);
        self.emitter.store_w_off(SCRATCH_0, host::STATE, offsets::EXCL_ADDR);
        match size {
            0 => self.emitter.ldrb_w_uxtw(rt, host::MEMORY, SCRATCH_0),
            1 => self.emitter.ldrh_w_uxtw(rt, host::MEMORY, SCRATCH_0),
            2 => self.emitter.ldr_w_uxtw(rt, host::MEMORY, SCRATCH_0),
            _ => {
                // One 64-bit load, so the pair is read in one piece.
                self.emitter.ldr_x_uxtw(SCRATCH_2, host::MEMORY, SCRATCH_0);
                self.emitter.store_x_off(SCRATCH_2, host::STATE, offsets::EXCL_VALUE);
                self.emitter.mov_w(rt, SCRATCH_2);
                self.emitter.lsr_x_imm(SCRATCH_2, SCRATCH_2, 32);
                self.emitter.mov_w(rt2, SCRATCH_2);
                return Ok(Flow::Next);
            }
        }
        // A w register load clears the upper half, so x(rt) is the value.
        self.emitter.store_x_off(rt, host::STATE, offsets::EXCL_VALUE);
        Ok(Flow::Next)
    }

    /// STREX{B,H,D} Rd, Rt(, Rt2), [Rn, #offset]: Rd = 0 if stored, 1 if not.
    pub(super) fn store_exclusive(
        &mut self,
        size: u32,
        rd: Reg,
        rt: Reg,
        rt2: Reg,
        rn: Reg,
        offset: u32,
    ) -> Result<Flow> {
        if rn == PC || rt == PC || rd == PC || rd == rn || rd == rt || force_sync_fallback() {
            return Err(());
        }
        if size == 3 && (rt2 == PC || rd == rt2) {
            return Err(());
        }
        self.exclusive_address(size, rn, offset);
        let (fail, done) = (self.emitter.label(), self.emitter.label());
        // The monitor is cleared whether or not the store happens.
        self.emitter.ldr_w_off(SCRATCH_1, host::STATE, offsets::EXCL_ADDR);
        self.emitter.eor_w(SCRATCH_1, SCRATCH_1, SCRATCH_0, shift::LSL, 0);
        self.emitter.mov_w_imm(SCRATCH_2, NO_EXCLUSIVE);
        self.emitter.store_w_off(SCRATCH_2, host::STATE, offsets::EXCL_ADDR);
        self.emitter.cbnz_w_to(SCRATCH_1, fail);
        self.emitter.ldr_x_off(SCRATCH_1, host::STATE, offsets::EXCL_VALUE);
        self.emitter.add_x_uxtw(SCRATCH_2, host::MEMORY, SCRATCH_0);
        let new = if size == 3 {
            self.emitter.mov_w(SCRATCH_5, rt);
            self.emitter.orr_x(SCRATCH_5, SCRATCH_5, rt2, shift::LSL, 32);
            SCRATCH_5
        } else {
            rt
        };
        if use_lse() {
            self.emitter.mov_x(SCRATCH_3, SCRATCH_1);
            self.emitter.casal(size, SCRATCH_1, new, SCRATCH_2);
            self.emitter.eor_x(SCRATCH_1, SCRATCH_1, SCRATCH_3);
            self.emitter.cbnz_x_to(SCRATCH_1, fail);
        } else {
            let (retry, differs) = (self.emitter.label(), self.emitter.label());
            self.emitter.bind(retry);
            self.emitter.ldaxr(size, SCRATCH_3, SCRATCH_2);
            self.emitter.eor_x(SCRATCH_4, SCRATCH_3, SCRATCH_1);
            self.emitter.cbnz_x_to(SCRATCH_4, differs);
            self.emitter.stlxr(size, SCRATCH_4, new, SCRATCH_2);
            self.emitter.cbnz_w_to(SCRATCH_4, retry);
            self.emitter.mov_w_imm(rd, 0);
            self.emitter.branch_to(done);
            self.emitter.bind(differs);
            self.emitter.clrex();
            self.emitter.bind(fail);
            self.emitter.mov_w_imm(rd, 1);
            self.emitter.bind(done);
            return Ok(Flow::Next);
        }
        self.emitter.mov_w_imm(rd, 0);
        self.emitter.branch_to(done);
        self.emitter.bind(fail);
        self.emitter.mov_w_imm(rd, 1);
        self.emitter.bind(done);
        Ok(Flow::Next)
    }

    /// MRS Rd, APSR: NZCV, Q and GE, with the other bits as Unicorn reads them.
    pub(super) fn read_apsr(&mut self, rd: Reg) -> Result<Flow> {
        if rd == PC {
            return Err(());
        }
        self.emitter.mrs_nzcv(SCRATCH_0);
        self.emitter.ldr_w_off(SCRATCH_1, host::STATE, offsets::CPSR_OTHER);
        self.emitter.orr_w(SCRATCH_0, SCRATCH_0, SCRATCH_1, shift::LSL, 0);
        self.emitter
            .mov_w_imm(SCRATCH_1, CPSR_FIXED.load(std::sync::atomic::Ordering::Relaxed));
        self.emitter.orr_w(rd, SCRATCH_0, SCRATCH_1, shift::LSL, 0);
        Ok(Flow::Next)
    }

    /// MSR APSR_<mask>, Rn: mask bit 3 writes NZCV and Q, bit 2 the GE bits. The
    /// control fields (bits 1-0) are left to the fallback.
    pub(super) fn write_apsr(&mut self, rn: Reg, mask: u32) -> Result<Flow> {
        if rn == PC || mask & 0b0011 != 0 || mask == 0 {
            return Err(());
        }
        let mut written = 0;
        if mask & 0b1000 != 0 {
            self.emitter.and_w_imm(SCRATCH_0, rn, 0xF000_0000, SCRATCH_1);
            self.emitter.msr_nzcv(SCRATCH_0);
            written |= 1 << 27;
        }
        if mask & 0b0100 != 0 {
            written |= 0x000F_0000;
        }
        self.emitter.ldr_w_off(SCRATCH_0, host::STATE, offsets::CPSR_OTHER);
        self.emitter.and_w_imm(SCRATCH_0, SCRATCH_0, !written, SCRATCH_1);
        self.emitter.and_w_imm(SCRATCH_2, rn, written, SCRATCH_1);
        self.emitter.orr_w(SCRATCH_0, SCRATCH_0, SCRATCH_2, shift::LSL, 0);
        self.emitter.store_w_off(SCRATCH_0, host::STATE, offsets::CPSR_OTHER);
        Ok(Flow::Next)
    }

    /// CLREX.
    pub(super) fn clear_exclusive(&mut self) {
        self.emitter.mov_w_imm(SCRATCH_0, NO_EXCLUSIVE);
        self.emitter.store_w_off(SCRATCH_0, host::STATE, offsets::EXCL_ADDR);
    }

    /// SWP / SWPB Rt, Rt2, [Rn]: Rt = old [Rn], [Rn] = Rt2, in one atomic step.
    pub(super) fn swap(&mut self, size: u32, rt: Reg, rt2: Reg, rn: Reg) -> Result<Flow> {
        if rn == PC || rt == PC || rt2 == PC || rn == rt || rn == rt2 || force_sync_fallback() {
            return Err(());
        }
        self.exclusive_address(size, rn, 0);
        self.emitter.add_x_uxtw(SCRATCH_2, host::MEMORY, SCRATCH_0);
        if use_lse() {
            self.emitter.swpal(size, rt2, SCRATCH_3, SCRATCH_2);
        } else {
            let retry = self.emitter.label();
            self.emitter.bind(retry);
            self.emitter.ldaxr(size, SCRATCH_3, SCRATCH_2);
            self.emitter.stlxr(size, SCRATCH_4, rt2, SCRATCH_2);
            self.emitter.cbnz_w_to(SCRATCH_4, retry);
        }
        self.emitter.mov_w(rt, SCRATCH_3);
        Ok(Flow::Next)
    }

    /// DSB (`kind` 4), DMB (5) or ISB (6): the host's inner-shareable barrier
    /// of the same kind; every option (ST, LD, OSH...) is treated as the full one.
    pub(super) fn barrier(&mut self, kind: u32) {
        match kind {
            4 => self.emitter.dsb_ish(),
            5 => self.emitter.dmb_ish(),
            _ => self.emitter.isb(),
        }
    }
}
