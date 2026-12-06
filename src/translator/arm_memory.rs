//! ARM (A32) memory, media, divide, load/store multiple, and coprocessor instruction decoders.
//!
//! Used by `super::arm::Translator::arm_body` to handle loads, stores, media bitfields,
//! division, LDM/STM, VFP, CP15 TLS/barriers, and supervisor calls.
//!
//! Uses `Translator` helpers from `super`, `super::thumb_memory`, and `super::vfp`.
//!
//! Main parts, in order: single and extra loads/stores, LDRD/STRD, shifted-register loads/stores,
//! media/bitfield ops, divide, load/store multiple, and coprocessor/SVC dispatch.

use super::parallel_math::{ParallelPrefix, ParallelShape};
use super::{emit_exit, emit_exit_to, exit, host, offsets, shift, Flow, Result, Translator};
use super::{LR, PC, SCRATCH_0, SCRATCH_1, SCRATCH_2, SCRATCH_3, SCRATCH_4, SCRATCH_6};

impl Translator {
    /// LDR/STR(B) with an immediate or (shifted) register offset.
    pub(super) fn arm_load_store(&mut self, word: u32) -> Result<Flow> {
        let register = (word >> 25) & 1 == 1;
        let (index, up, byte, write_bit, load) = (
            (word >> 24) & 1 == 1,
            (word >> 23) & 1 == 1,
            (word >> 22) & 1 == 1,
            (word >> 21) & 1 == 1,
            (word >> 20) & 1 == 1,
        );
        let (rn, rt) = ((word >> 16) & 0xF, (word >> 12) & 0xF);
        let size = if byte { 1 } else { 4 };
        // Post-indexed forms always write back (P=0 W=1 is the unprivileged form: same in user code).
        let writeback = write_bit || !index;
        if register {
            let (rm, kind, amount) = (word & 0xF, (word >> 5) & 3, (word >> 7) & 0x1F);
            return self.load_store_register(load, size, false, rt, rn, rm, kind, amount, up, index, writeback);
        }
        let imm = word & 0xFFF;
        let offset = if up { imm } else { imm.wrapping_neg() };
        self.load_store(load, size, false, rt, rn, offset, index, writeback)
    }

    /// LDRH/STRH/LDRSB/LDRSH/LDRD/STRD.
    pub(super) fn arm_extra_load_store(&mut self, word: u32) -> Result<Flow> {
        let (index, up, immediate, write_bit, load_bit) = (
            (word >> 24) & 1 == 1,
            (word >> 23) & 1 == 1,
            (word >> 22) & 1 == 1,
            (word >> 21) & 1 == 1,
            (word >> 20) & 1 == 1,
        );
        let (rn, rt) = ((word >> 16) & 0xF, (word >> 12) & 0xF);
        if !index && write_bit {
            return Err(()); // unprivileged forms
        }
        let writeback = write_bit || !index;
        let (load, size, signed) = match ((word >> 5) & 3, load_bit) {
            (1, false) => (false, 2, false),
            (1, true) => (true, 2, false),
            (2, false) => return self.arm_dual(word, true),
            (2, true) => (true, 1, true),
            (3, false) => return self.arm_dual(word, false),
            (3, true) => (true, 2, true),
            _ => return Err(()),
        };
        if immediate {
            let imm = ((word >> 4) & 0xF0) | (word & 0xF);
            let offset = if up { imm } else { imm.wrapping_neg() };
            self.load_store(load, size, signed, rt, rn, offset, index, writeback)
        } else {
            self.load_store_register(
                load,
                size,
                signed,
                rt,
                rn,
                word & 0xF,
                shift::LSL,
                0,
                up,
                index,
                writeback,
            )
        }
    }

    /// LDRD/STRD Rt, Rt+1.
    fn arm_dual(&mut self, word: u32, load: bool) -> Result<Flow> {
        let (index, up, immediate, write_bit) = (
            (word >> 24) & 1 == 1,
            (word >> 23) & 1 == 1,
            (word >> 22) & 1 == 1,
            (word >> 21) & 1 == 1,
        );
        let (rn, rt) = ((word >> 16) & 0xF, (word >> 12) & 0xF);
        let writeback = write_bit || !index;
        if rt % 2 == 1 || rt == LR || (rn == PC && writeback) {
            return Err(());
        }
        let rt2 = rt + 1;
        if load && writeback && (rt == rn || rt2 == rn) {
            return Err(());
        }
        // SCRATCH_2 = the offset
        if immediate {
            let imm = ((word >> 4) & 0xF0) | (word & 0xF);
            self.emitter
                .mov_w_imm(SCRATCH_2, if up { imm } else { imm.wrapping_neg() });
        } else {
            let rm = word & 0xF;
            if rm == PC || (load && (rm == rt || rm == rt2)) {
                return Err(());
            }
            if up {
                self.emitter.mov_w(SCRATCH_2, rm);
            } else {
                self.emitter.sub_w(SCRATCH_2, super::ZR, rm, shift::LSL, 0);
            }
        }
        let base = self.read(rn, SCRATCH_1);
        if index {
            self.emitter.add_w(SCRATCH_0, base, SCRATCH_2, shift::LSL, 0);
        } else {
            self.emitter.mov_w(SCRATCH_0, base);
        }
        self.emitter.add_x_uxtw(SCRATCH_1, host::MEMORY, SCRATCH_0);
        if load {
            // One LDP even when rt is the base register (the address is in SCRATCH_1): an
            // 8-byte-aligned LDRD is one single-copy-atomic read on LPAE cores, and so is
            // this LDP on hosts with FEAT_LSE2 (every ARMv8.4+ core, the Pixel 10's too).
            // Two separate loads let another core's write land between them.
            self.emitter.ldp_w_off(rt, rt2, SCRATCH_1, 0);
        } else {
            self.emitter.stp_w_off(rt, rt2, SCRATCH_1, 0);
        }
        if writeback {
            self.emitter.add_w(rn, rn, SCRATCH_2, shift::LSL, 0);
        }
        Ok(Flow::Next)
    }

    /// A single load/store whose offset is register `rm` shifted by an immediate.
    #[allow(clippy::too_many_arguments)]
    fn load_store_register(
        &mut self,
        load: bool,
        size: u32,
        signed: bool,
        rt: u32,
        rn: u32,
        rm: u32,
        kind: u32,
        amount: u32,
        up: bool,
        index: bool,
        writeback: bool,
    ) -> Result<Flow> {
        if rm == PC || (writeback && (rn == PC || rn == rm)) || (!load && rt == PC) || (load && writeback && rt == rn) {
            return Err(());
        }
        // Without write-back, LSL/LSR/ASR by 1-31 go inside the add (ARM64 has those forms).
        let folded = !writeback && index && kind != shift::ROR && (1..32).contains(&amount);
        // SCRATCH_2 = the shifted offset (a copy, so a load into rm cannot change the write-back).
        let (offset, kind, amount) = if folded || (kind == shift::LSL && amount == 0 && !writeback) {
            (rm, kind, amount)
        } else {
            self.shift_immediate(SCRATCH_2, rm, kind, amount, false);
            (SCRATCH_2, shift::LSL, 0)
        };
        let base = self.read(rn, SCRATCH_1);
        let address = if index {
            if up {
                self.emitter.add_w(SCRATCH_0, base, offset, kind, amount);
            } else {
                self.emitter.sub_w(SCRATCH_0, base, offset, kind, amount);
            }
            SCRATCH_0
        } else {
            base
        };
        let target = if rt == PC { SCRATCH_6 } else { rt };
        self.access(load, size, signed, target, address);
        if writeback {
            if index {
                self.emitter.mov_w(rn, SCRATCH_0);
            } else if up {
                self.emitter.add_w(rn, rn, offset, shift::LSL, 0);
            } else {
                self.emitter.sub_w(rn, rn, offset, shift::LSL, 0);
            }
        }
        if rt == PC {
            if size != 4 {
                return Err(());
            }
            emit_exit_to(&mut self.emitter, SCRATCH_6);
            return Ok(Flow::End);
        }
        Ok(Flow::Next)
    }

    pub(super) fn arm_media(&mut self, word: u32) -> Result<Flow> {
        if word & 0x0F80_0F10 == 0x0600_0F10 {
            // Parallel addition/subtraction (signed/unsigned normal, saturating, and halving).
            let prefix = match (word >> 20) & 7 {
                0b001 => ParallelPrefix::Signed,
                0b010 => ParallelPrefix::SignedSaturating,
                0b011 => ParallelPrefix::SignedHalving,
                0b101 => ParallelPrefix::Unsigned,
                0b110 => ParallelPrefix::UnsignedSaturating,
                0b111 => ParallelPrefix::UnsignedHalving,
                _ => return Err(()),
            };
            let shape = match (word >> 5) & 7 {
                0b000 => ParallelShape::Add16,
                0b001 => ParallelShape::AddSubExchange,
                0b010 => ParallelShape::SubAddExchange,
                0b011 => ParallelShape::Sub16,
                0b100 => ParallelShape::Add8,
                0b111 => ParallelShape::Sub8,
                _ => return Err(()),
            };
            let (rn, rd, rm) = ((word >> 16) & 0xF, (word >> 12) & 0xF, word & 0xF);
            if rd == PC || rn == PC || rm == PC {
                return Err(());
            }
            self.parallel_arithmetic(prefix, shape, rd, rn, rm);
            return Ok(Flow::Next);
        }
        if word & 0x0FF0_0FF0 == 0x0680_0FB0 {
            // SEL Rd, Rn, Rm
            let (rn, rd, rm) = ((word >> 16) & 0xF, (word >> 12) & 0xF, word & 0xF);
            if rd == PC || rn == PC || rm == PC {
                return Err(());
            }
            self.select_bytes(rd, rn, rm);
            return Ok(Flow::Next);
        }
        if word & 0x0FF0_0090 == 0x0700_0010 {
            // SMLAD{X} / SMLSD{X} / SMUAD{X} / SMUSD{X}: Rd=19:16, Ra=15:12, Rm=11:8, Rn=3:0
            let (rd, ra, rm, rn) = ((word >> 16) & 0xF, (word >> 12) & 0xF, (word >> 8) & 0xF, word & 0xF);
            if rd == PC || rm == PC || rn == PC {
                return Err(());
            }
            let op2 = (word >> 5) & 3;
            let accumulate = (ra != PC).then_some(ra);
            self.dual_multiply(rd, rn, rm, accumulate, (op2 & 2) != 0, (op2 & 1) != 0);
            return Ok(Flow::Next);
        }
        if word & 0x0FF0_00F0 == 0x0780_0010 {
            // USAD8 / USADA8: Rd=19:16, Ra=15:12 (PC = USAD8), Rm=11:8, Rn=3:0
            let (rd, ra, rm, rn) = ((word >> 16) & 0xF, (word >> 12) & 0xF, (word >> 8) & 0xF, word & 0xF);
            if rd == PC || rm == PC || rn == PC {
                return Err(());
            }
            let accumulate = (ra != PC).then_some(ra);
            self.unsigned_sum_abs_diff(rd, rn, rm, accumulate);
            return Ok(Flow::Next);
        }
        if word & 0x0FA0_0030 == 0x06A0_0010 {
            // SSAT / USAT (U = bit 22): sat = 20-16, Rd = 15-12, imm5 = 11-7, sh = bit 6, Rn = 3-0
            let signed = (word >> 22) & 1 == 0;
            let (rd, rn) = ((word >> 12) & 0xF, word & 0xF);
            let bits = ((word >> 16) & 0x1F) + signed as u32;
            let kind = if (word >> 6) & 1 == 1 { shift::ASR } else { shift::LSL };
            return self.saturate_instruction(rd, rn, signed, bits, kind, (word >> 7) & 0x1F);
        }
        if word & 0x0FB0_0FF0 == 0x06A0_0F30 {
            // SSAT16 / USAT16 (U = bit 22): sat = 19-16, Rd = 15-12, Rn = 3-0
            let signed = (word >> 22) & 1 == 0;
            let bits = ((word >> 16) & 0xF) + signed as u32;
            return self.saturate_halves_instruction((word >> 12) & 0xF, word & 0xF, signed, bits);
        }
        if word & 0x0FF0_0030 == 0x0680_0010 {
            // PKHBT / PKHTB: Rn = 19-16, Rd = 15-12, imm5 = 11-7, tb = bit 6, Rm = 3-0
            let (rn, rd, rm) = ((word >> 16) & 0xF, (word >> 12) & 0xF, word & 0xF);
            if rd == PC || rn == PC || rm == PC {
                return Err(());
            }
            self.pack_halfwords(rd, rn, rm, (word >> 6) & 1 == 1, (word >> 7) & 0x1F);
            return Ok(Flow::Next);
        }
        if word & 0x0FF0_00D0 == 0x0750_0010 {
            // SMMUL / SMMLA (R: rounded): Rd = 19-16, Ra = 15-12 (PC = none), Rm = 11-8, Rn = 3-0
            let (rd, ra, rm, rn) = ((word >> 16) & 0xF, (word >> 12) & 0xF, (word >> 8) & 0xF, word & 0xF);
            if rd == PC || rm == PC || rn == PC {
                return Err(());
            }
            let accumulate = (ra != PC).then_some(ra);
            self.most_significant_multiply(rd, rn, rm, accumulate, (word >> 5) & 1 == 1);
            return Ok(Flow::Next);
        }
        let (rd, rm) = ((word >> 12) & 0xF, word & 0xF);
        if word & 0x0FE0_0070 == 0x07E0_0050 || word & 0x0FE0_0070 == 0x07A0_0050 {
            // UBFX / SBFX Rd, Rn, #lsb, #width
            let (width, lsb) = (((word >> 16) & 0x1F) + 1, (word >> 7) & 0x1F);
            if rd == PC || rm == PC || lsb + width > 32 {
                return Err(());
            }
            if (word >> 22) & 1 == 1 {
                self.emitter.ubfx_w(rd, rm, lsb, width);
            } else {
                self.emitter.sbfx_w(rd, rm, lsb, width);
            }
            return Ok(Flow::Next);
        }
        if word & 0x0FE0_0070 == 0x07C0_0010 {
            // BFI / BFC (Rn = PC)
            let (msb, lsb) = ((word >> 16) & 0x1F, (word >> 7) & 0x1F);
            if rd == PC || msb < lsb {
                return Err(());
            }
            let source = if rm == PC { super::ZR } else { rm };
            self.emitter.bfi_w(rd, source, lsb, msb - lsb + 1);
            return Ok(Flow::Next);
        }
        if word & 0x0F80_03F0 == 0x0680_0070 {
            // SXTB/SXTH/UXTB/UXTH, with an add when Rn is not the PC
            let rn = (word >> 16) & 0xF;
            if rd == PC || rm == PC {
                return Err(());
            }
            let rotation = ((word >> 10) & 3) * 8;
            if rotation == 0 {
                self.emitter.mov_w(SCRATCH_2, rm);
            } else {
                self.emitter.ror_w_imm(SCRATCH_2, rm, rotation);
            }
            match (word >> 20) & 7 {
                0b010 => self.emitter.sxtb_w(SCRATCH_2, SCRATCH_2),
                0b011 => self.emitter.sxth_w(SCRATCH_2, SCRATCH_2),
                0b110 => self.emitter.uxtb_w(SCRATCH_2, SCRATCH_2),
                0b111 => self.emitter.uxth_w(SCRATCH_2, SCRATCH_2),
                // SXTB16/UXTB16, SXTAB16/UXTAB16: two halfwords
                op @ (0b000 | 0b100) => {
                    let add = if rn == PC { None } else { Some(rn) };
                    self.emitter
                        .extend_bytes16(rd, add, SCRATCH_2, op == 0b000, SCRATCH_3, SCRATCH_4);
                    return Ok(Flow::Next);
                }
                _ => return Err(()),
            }
            if rn == PC {
                self.emitter.mov_w(rd, SCRATCH_2);
            } else {
                self.emitter.add_w(rd, rn, SCRATCH_2, shift::LSL, 0);
            }
            return Ok(Flow::Next);
        }
        if rd != PC && rm != PC {
            match word & 0x0FFF_0FF0 {
                0x06BF_0F30 => self.emitter.rev_w(rd, rm),
                0x06BF_0FB0 => self.emitter.rev16_w(rd, rm),
                0x06FF_0F30 => self.emitter.rbit_w(rd, rm),
                0x06FF_0FB0 => {
                    self.emitter.rev16_w(rd, rm); // REVSH
                    self.emitter.sxth_w(rd, rd);
                }
                _ => return self.arm_divide(word),
            }
            return Ok(Flow::Next);
        }
        Err(())
    }

    /// SDIV / UDIV Rd, Rn, Rm (division by zero gives 0 on both).
    fn arm_divide(&mut self, word: u32) -> Result<Flow> {
        let (rd, rm, rn) = ((word >> 16) & 0xF, (word >> 8) & 0xF, word & 0xF);
        if rd == PC || rm == PC || rn == PC {
            return Err(());
        }
        match word & 0x0FF0_F0F0 {
            0x0710_F010 => self.emitter.sdiv_w(rd, rn, rm),
            0x0730_F010 => self.emitter.udiv_w(rd, rn, rm),
            _ => return Err(()),
        }
        Ok(Flow::Next)
    }

    /// LDM/STM (all four modes; push and pop are these).
    pub(super) fn arm_multiple(&mut self, word: u32) -> Result<Flow> {
        let (before, up, user, writeback, load) = (
            (word >> 24) & 1 == 1,
            (word >> 23) & 1 == 1,
            (word >> 22) & 1 == 1,
            (word >> 21) & 1 == 1,
            (word >> 20) & 1 == 1,
        );
        let (rn, list) = ((word >> 16) & 0xF, word & 0xFFFF);
        if user {
            return Err(());
        }
        self.load_store_multiple_at(load, rn, list, up, before, writeback)
    }

    pub(super) fn arm_coprocessor(&mut self, word: u32) -> Result<Flow> {
        if (word >> 9) & 7 == 0b101 && (word >> 24) & 0xF != 0xF {
            return self.vfp(word);
        }
        if word & 0x0FFF_0FFF == 0x0E1D_0F70 {
            // MRC p15, 0, Rt, c13, c0, 3: TPIDRURO (bionic's thread pointer)
            let rt = (word >> 12) & 0xF;
            if rt == PC {
                return Err(());
            }
            self.emitter.ldr_w_off(rt, host::STATE, offsets::TLS);
            return Ok(Flow::Next);
        }
        // The condition was already handled by arm_instruction; match as if AL.
        if let Some(kind) = super::cp15_barrier((word & 0x0FFF_FFFF) | 0xE000_0000) {
            self.barrier(kind);
            return Ok(Flow::Next);
        }
        if (word >> 24) & 0xF == 0xF {
            // SVC: a Linux system call made straight from game code (the dispatcher runs it).
            let next = self.next_pc();
            emit_exit(&mut self.emitter, next, exit::SYSCALL);
            return Ok(Flow::End);
        }
        Err(()) // other coprocessors: Unicorn
    }
}
