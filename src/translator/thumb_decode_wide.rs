//! Wide 32-bit Thumb-2 instruction decoders: loads/stores, data ops, branches, and coprocessors.
//!
//! Used by `super::Translator::instruction` when a Thumb halfword starts with `11101`, `11110`,
//! or `11111`. Uses `super::{cond, cp15_barrier, emit_exit_to, expand_immediate, host, offsets,
//! shift, sign_extend}` and sibling ALU, memory, multiply, NEON, and VFP helpers on `Translator`.
//!
//! Main parts, in order: `thumb32` dispatch, `pack_halfwords`, load/store multiple/dual/exclusive/table,
//! shifted-register and immediate data ops, branches/misc control, single loads/stores,
//! register/extend/reverse ops, and coprocessor/NEON/VFP dispatch.

use super::parallel_math::{ParallelPrefix, ParallelShape};
use super::{
    cond, cp15_barrier, emit_exit_to, expand_immediate, host, offsets, shift, sign_extend, Flow, Operand, Result,
    Translator, ZR,
};
use super::{LR, PC, SCRATCH_0, SCRATCH_1, SCRATCH_2, SCRATCH_3, SCRATCH_4, SCRATCH_5, SCRATCH_6, SP};

impl Translator {
    pub(super) fn thumb32(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let op1 = (first_half >> 11) & 3;
        let op2 = (first_half >> 4) & 0x7F;
        match op1 {
            0b01 => {
                if op2 & 0b1100100 == 0b0000000 {
                    self.load_store_multiple32(first_half, second_half)
                } else if op2 & 0b1100100 == 0b0000100 {
                    self.load_store_dual(first_half, second_half)
                } else if op2 & 0b1100000 == 0b0100000 {
                    self.data_shifted_register(first_half, second_half)
                } else {
                    self.coprocessor(first_half, second_half)
                }
            }
            0b10 => {
                if second_half & 0x8000 == 0 {
                    if op2 & 0b0100000 == 0 {
                        self.data_modified_immediate(first_half, second_half)
                    } else {
                        self.data_plain_immediate(first_half, second_half)
                    }
                } else {
                    self.branch_misc(first_half, second_half)
                }
            }
            _ => {
                if op2 & 0b1110001 == 0b0000000 {
                    self.store_single(first_half, second_half)
                } else if op2 & 0b1100111 == 0b0000001 || op2 & 0b1100111 == 0b0000011 || op2 & 0b1100111 == 0b0000101 {
                    self.load_single(first_half, second_half)
                } else if op2 & 0b1110000 == 0b0100000 {
                    self.data_register(first_half, second_half)
                } else if op2 & 0b1111000 == 0b0110000 {
                    self.multiply(first_half, second_half)
                } else if op2 & 0b1111000 == 0b0111000 {
                    self.long_multiply(first_half, second_half)
                } else if op2 & 0b1110001 == 0b0010000 {
                    // Advanced SIMD loads and stores: 1111 1001 is ARM's 1111 0100
                    self.neon_load_store(0xF400_0000 | ((first_half & 0xFF) << 16) | second_half)
                } else if op2 & 0b1000000 == 0b1000000 {
                    self.coprocessor(first_half, second_half)
                } else {
                    Err(())
                }
            }
        }
    }

    /// PKHBT: rd = rn bottom | (rm << amount) top; PKHTB: rd = rn top | (rm asr amount) bottom
    /// (an amount of 0 means 32 for PKHTB).
    pub(super) fn pack_halfwords(&mut self, rd: u32, rn: u32, rm: u32, top_bottom: bool, amount: u32) {
        let emitter = &mut self.emitter;
        if top_bottom {
            emitter.asr_w_imm(SCRATCH_4, rm, if amount == 0 { 31 } else { amount });
            emitter.mov_w(SCRATCH_5, rn);
            emitter.bfi_w(SCRATCH_5, SCRATCH_4, 0, 16);
            emitter.mov_w(rd, SCRATCH_5);
        } else {
            emitter.lsl_w_imm(SCRATCH_4, rm, amount);
            emitter.bfi_w(SCRATCH_4, rn, 0, 16);
            emitter.mov_w(rd, SCRATCH_4);
        }
    }

    fn load_store_multiple32(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let op = (first_half >> 7) & 3;
        let (writeback, load, rn) = ((first_half >> 5) & 1 == 1, (first_half >> 4) & 1 == 1, first_half & 0xF);
        let list = second_half & 0xDFFF;
        match op {
            0b01 => self.load_store_multiple(load, rn, list, true, writeback),
            0b10 => self.load_store_multiple(load, rn, list, false, writeback),
            _ => Err(()),
        }
    }

    fn load_store_dual(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let (pre_index, add_up, writeback, is_load, rn) = (
            (first_half >> 8) & 1,
            (first_half >> 7) & 1,
            (first_half >> 5) & 1,
            (first_half >> 4) & 1,
            first_half & 0xF,
        );
        let (rt, rt2, imm8) = ((second_half >> 12) & 0xF, (second_half >> 8) & 0xF, second_half & 0xFF);
        if pre_index == 0 && writeback == 0 {
            // exclusive accesses and table branches
            return self.exclusive_or_table(first_half, second_half);
        }
        if rt == PC || rt2 == PC || rn == PC && writeback == 1 {
            return Err(());
        }
        let offset = if add_up == 1 {
            imm8 * 4
        } else {
            (imm8 * 4).wrapping_neg()
        };
        let base = if rn == PC {
            self.emitter.mov_w_imm(
                SCRATCH_0,
                (self.pc_value() & !3).wrapping_add(if pre_index == 1 { offset } else { 0 }),
            );
            SCRATCH_0
        } else if pre_index == 1 {
            self.emitter.add_w_any(SCRATCH_0, rn, offset, SCRATCH_1);
            SCRATCH_0
        } else {
            rn
        };
        self.emitter.add_x_uxtw(SCRATCH_1, host::MEMORY, base);
        if is_load == 1 {
            if rt == rt2 || (writeback == 1 && (rt == rn || rt2 == rn)) {
                return Err(());
            }
            // One LDP even when rt is the base register (the address is in SCRATCH_1): an
            // 8-byte-aligned LDRD is one single-copy-atomic read on LPAE cores, and so is
            // this LDP on hosts with FEAT_LSE2 (every ARMv8.4+ core, the Pixel 10's too).
            // Two separate loads let another core's write land between them.
            self.emitter.ldp_w_off(rt, rt2, SCRATCH_1, 0);
        } else {
            self.emitter.stp_w_off(rt, rt2, SCRATCH_1, 0);
        }
        if writeback == 1 {
            self.emitter.add_w_any(rn, rn, offset, SCRATCH_2);
        }
        Ok(Flow::Next)
    }

    fn exclusive_or_table(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let rn = first_half & 0xF;
        let op = (first_half >> 4) & 0x1F; // bits 8:4 of first_half = 0 U 1 0 L with P=W=0
        let (rt, rd) = ((second_half >> 12) & 0xF, (second_half >> 8) & 0xF);
        match op {
            // STREX Rd, Rt, [Rn, #imm8*4]
            0b00100 => self.store_exclusive(2, rd, rt, 0, rn, (second_half & 0xFF) * 4),
            // LDREX Rt, [Rn, #imm8*4]
            0b00101 => self.load_exclusive(2, rt, 0, rn, (second_half & 0xFF) * 4),
            0b01101 => {
                let kind = (second_half >> 4) & 0xF;
                let rm = second_half & 0xF;
                match kind {
                    0 | 1 => {
                        // TBB / TBH [Rn, Rm(, lsl #1)]
                        let base_reg = self.read(rn, SCRATCH_1);
                        if kind == 0 {
                            self.emitter.add_w(SCRATCH_0, base_reg, rm, shift::LSL, 0);
                            self.emitter.ldrb_w_uxtw(SCRATCH_2, host::MEMORY, SCRATCH_0);
                        } else {
                            self.emitter.add_w(SCRATCH_0, base_reg, rm, shift::LSL, 1);
                            self.emitter.ldrh_w_uxtw(SCRATCH_2, host::MEMORY, SCRATCH_0);
                        }
                        self.emitter.mov_w_imm(SCRATCH_6, self.pc_value() | 1);
                        self.emitter.add_w(SCRATCH_6, SCRATCH_6, SCRATCH_2, shift::LSL, 1);
                        emit_exit_to(&mut self.emitter, SCRATCH_6);
                        Ok(Flow::End)
                    }
                    // LDREXB / LDREXH / LDREXD Rt, Rt2 (bits 11-8), [Rn]
                    4 => self.load_exclusive(0, rt, 0, rn, 0),
                    5 => self.load_exclusive(1, rt, 0, rn, 0),
                    7 => self.load_exclusive(3, rt, rd, rn, 0),
                    _ => Err(()),
                }
            }
            0b01100 => {
                // STREXB / STREXH / STREXD Rd (bits 3-0), Rt, Rt2 (bits 11-8), [Rn]
                let (rd, rt2) = (second_half & 0xF, (second_half >> 8) & 0xF);
                match (second_half >> 4) & 0xF {
                    4 => self.store_exclusive(0, rd, rt, 0, rn, 0),
                    5 => self.store_exclusive(1, rd, rt, 0, rn, 0),
                    7 => self.store_exclusive(3, rd, rt, rt2, rn, 0),
                    _ => Err(()),
                }
            }
            _ => Err(()),
        }
    }

    fn data_shifted_register(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let op = (first_half >> 5) & 0xF;
        let set_flags = (first_half >> 4) & 1 == 1;
        let (rn, rd, rm) = (first_half & 0xF, (second_half >> 8) & 0xF, second_half & 0xF);
        let amount = (((second_half >> 12) & 7) << 2) | ((second_half >> 6) & 3);
        let kind = (second_half >> 4) & 3;
        if op == 0b0110 {
            // PKHBT / PKHTB (tb = bit 5)
            if set_flags || kind & 1 != 0 || rd == PC || rn == PC || rm == PC {
                return Err(());
            }
            self.pack_halfwords(rd, rn, rm, kind >> 1 == 1, amount);
            return Ok(Flow::Next);
        }
        if rm == PC || rd == PC && !(set_flags && matches!(op, 0b0000 | 0b0100 | 0b1000 | 0b1101)) {
            return Err(());
        }
        let logical = matches!(op, 0b0000..=0b0100);
        if (1..32).contains(&amount) && !(set_flags && logical) {
            // No shifter carry wanted: ARM64 shifts the operand inside the op.
            return self.data_processing(op, set_flags, rd, rn, Operand::Shifted(rm, kind, amount), None);
        }
        let carry = self.shift_immediate(SCRATCH_2, rm, kind, amount, set_flags && logical);
        let carry = if carry && set_flags && logical {
            Some(SCRATCH_3)
        } else {
            None
        };
        self.data_processing(op, set_flags, rd, rn, Operand::Reg(SCRATCH_2), carry)
    }

    fn data_modified_immediate(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let op = (first_half >> 5) & 0xF;
        let set_flags = (first_half >> 4) & 1 == 1;
        let (rn, rd) = (first_half & 0xF, (second_half >> 8) & 0xF);
        let imm12 = (((first_half >> 10) & 1) << 11) | (((second_half >> 12) & 7) << 8) | (second_half & 0xFF);
        let (value, carry) = expand_immediate(imm12);
        if rd == PC && !(set_flags && matches!(op, 0b0000 | 0b0100 | 0b1000 | 0b1101)) {
            return Err(());
        }
        let logical = matches!(op, 0b0000..=0b0100);
        let carry = match carry {
            Some(carry_bit) if set_flags && logical => {
                self.emitter.mov_w_imm(SCRATCH_3, carry_bit as u32);
                Some(SCRATCH_3)
            }
            _ => None,
        };
        self.data_processing(op, set_flags, rd, rn, Operand::Imm(value), carry)
    }

    fn data_plain_immediate(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let op = (first_half >> 4) & 0x1F;
        let (rn, rd) = (first_half & 0xF, (second_half >> 8) & 0xF);
        let imm12 = (((first_half >> 10) & 1) << 11) | (((second_half >> 12) & 7) << 8) | (second_half & 0xFF);
        if rd == PC {
            return Err(());
        }
        match op {
            0b00000 => {
                // ADDW / ADR
                if rn == PC {
                    self.emitter.mov_w_imm(rd, (self.pc_value() & !3).wrapping_add(imm12));
                } else {
                    self.emitter.add_w_any(rd, rn, imm12, SCRATCH_1);
                }
            }
            0b01010 => {
                // SUBW / ADR (subtract)
                if rn == PC {
                    self.emitter.mov_w_imm(rd, (self.pc_value() & !3).wrapping_sub(imm12));
                } else {
                    self.emitter.add_w_any(rd, rn, imm12.wrapping_neg(), SCRATCH_1);
                }
            }
            0b00100 => {
                // MOVW
                let imm16 = ((first_half & 0xF) << 12) | imm12;
                self.emitter.mov_w_imm(rd, imm16);
            }
            0b01100 => {
                // MOVT
                let imm16 = ((first_half & 0xF) << 12) | imm12;
                self.emitter.emit(0x72A0_0000 | (imm16 << 5) | rd); // movk wd, #imm16, lsl 16
            }
            0b10100 | 0b11100 => {
                // SBFX / UBFX
                let lsb = (((second_half >> 12) & 7) << 2) | ((second_half >> 6) & 3);
                let width = (second_half & 0x1F) + 1;
                if rn == PC || lsb + width > 32 {
                    return Err(());
                }
                if op == 0b10100 {
                    self.emitter.sbfx_w(rd, rn, lsb, width);
                } else {
                    self.emitter.ubfx_w(rd, rn, lsb, width);
                }
            }
            0b10000 | 0b10010 | 0b11000 | 0b11010 => {
                // SSAT / USAT Rd, #sat, Rn{, LSL/ASR #imm} (sh = bit 1 of op); ASR #0 is the
                // halfword form SSAT16 / USAT16
                let signed = op & 0b01000 == 0;
                let amount = (((second_half >> 12) & 7) << 2) | ((second_half >> 6) & 3);
                let kind = if op & 0b10 != 0 { shift::ASR } else { shift::LSL };
                if kind == shift::ASR && amount == 0 {
                    let bits = (second_half & 0xF) + signed as u32;
                    return self.saturate_halves_instruction(rd, rn, signed, bits);
                }
                let bits = (second_half & 0x1F) + signed as u32;
                return self.saturate_instruction(rd, rn, signed, bits, kind, amount);
            }
            0b10110 => {
                // BFI / BFC
                let lsb = (((second_half >> 12) & 7) << 2) | ((second_half >> 6) & 3);
                let msb = second_half & 0x1F;
                if msb < lsb {
                    return Err(());
                }
                let width = msb - lsb + 1;
                let source = if rn == PC { ZR } else { rn };
                self.emitter.bfi_w(rd, source, lsb, width);
            }
            _ => return Err(()),
        }
        Ok(Flow::Next)
    }

    fn branch_misc(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let sign_bit = (first_half >> 10) & 1;
        let (j1, j2) = ((second_half >> 13) & 1, (second_half >> 11) & 1);
        // second_half bits 14 and 12 pick the form.
        match ((second_half >> 14) & 1, (second_half >> 12) & 1) {
            (0, 0) => {
                let condition = (first_half >> 6) & 0xF;
                if condition >= 0xE {
                    return self.misc_control(first_half, second_half);
                }
                let imm = (sign_bit << 20)
                    | (j2 << 19)
                    | (j1 << 18)
                    | ((first_half & 0x3F) << 12)
                    | ((second_half & 0x7FF) << 1);
                let target = self.pc_value().wrapping_add(sign_extend(imm, 21));
                Ok(self.branch(target, condition, true))
            }
            (bit14, bit12) => {
                let i1 = (!(j1 ^ sign_bit)) & 1;
                let i2 = (!(j2 ^ sign_bit)) & 1;
                let imm = (sign_bit << 24)
                    | (i1 << 23)
                    | (i2 << 22)
                    | ((first_half & 0x3FF) << 12)
                    | ((second_half & 0x7FF) << 1);
                let offset = sign_extend(imm, 25);
                match (bit14, bit12) {
                    (0, _) => Ok(self.branch(self.pc_value().wrapping_add(offset), cond::AL, true)),
                    (_, 1) => {
                        // BL
                        self.emitter.mov_w_imm(LR, self.next_pc() | 1);
                        Ok(self.branch(self.pc_value().wrapping_add(offset), cond::AL, true))
                    }
                    _ => {
                        // BLX to ARM code
                        self.emitter.mov_w_imm(LR, self.next_pc() | 1);
                        let target = (self.pc_value() & !3).wrapping_add(offset) & !3;
                        Ok(self.branch(target, cond::AL, false))
                    }
                }
            }
        }
    }

    fn misc_control(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        if first_half == 0xF3BF && second_half & 0xFFF0 == 0x8F20 {
            self.clear_exclusive();
            return Ok(Flow::Next);
        }
        if first_half == 0xF3BF && second_half & 0xFF00 == 0x8F00 && matches!((second_half >> 4) & 0xF, 4..=6) {
            self.barrier((second_half >> 4) & 0xF);
            return Ok(Flow::Next);
        }
        if first_half == 0xF3AF && second_half == 0x8000 {
            return Ok(Flow::Next);
        }
        if first_half & 0xFFF0 == 0xF380 && second_half & 0xF0FF == 0x8000 {
            return self.write_apsr(first_half & 0xF, (second_half >> 8) & 0xF); // MSR APSR_<mask>, Rn
        }
        if first_half == 0xF3EF && second_half & 0xF0FF == 0x8000 {
            return self.read_apsr((second_half >> 8) & 0xF); // MRS Rd, APSR
        }
        Err(())
    }

    fn store_single(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let size = match (first_half >> 5) & 3 {
            0 => 1,
            1 => 2,
            2 => 4,
            _ => return Err(()),
        };
        self.single(false, size, false, first_half, second_half)
    }

    fn load_single(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let size = match (first_half >> 5) & 3 {
            0 => 1,
            1 => 2,
            2 => 4,
            _ => return Err(()),
        };
        let signed = (first_half >> 8) & 1 == 1;
        let rt = (second_half >> 12) & 0xF;
        if rt == PC && size != 4 {
            // PLD / PLI and unallocated hints
            return if size == 1 || size == 2 {
                Ok(Flow::Next)
            } else {
                Err(())
            };
        }
        self.single(true, size, signed, first_half, second_half)
    }

    fn single(&mut self, load: bool, size: u32, signed: bool, first_half: u32, second_half: u32) -> Result<Flow> {
        let rn = first_half & 0xF;
        let rt = (second_half >> 12) & 0xF;
        if rn == PC {
            if !load {
                return Err(());
            }
            let up = (first_half >> 7) & 1 == 1;
            let imm = second_half & 0xFFF;
            let offset = if up { imm } else { imm.wrapping_neg() };
            return self.load_store(true, size, signed, rt, PC, offset, true, false);
        }
        if (first_half >> 7) & 1 == 1 {
            // imm12
            return self.load_store(load, size, signed, rt, rn, second_half & 0xFFF, true, false);
        }
        if (second_half >> 11) & 1 == 1 {
            // imm8 with P/U/W (P=0,W=0 is undefined; 1110 = unprivileged = plain)
            let (pre_index, add_up, writeback) =
                ((second_half >> 10) & 1, (second_half >> 9) & 1, (second_half >> 8) & 1);
            if pre_index == 0 && writeback == 0 {
                return Err(());
            }
            let imm = second_half & 0xFF;
            let offset = if add_up == 1 { imm } else { imm.wrapping_neg() };
            return self.load_store(load, size, signed, rt, rn, offset, pre_index == 1, writeback == 1);
        }
        if (second_half >> 6) & 0x3F == 0 {
            // register offset: [Rn, Rm, LSL #imm2]
            let (rm, amount) = (second_half & 0xF, (second_half >> 4) & 3);
            if rm == PC || rm == SP {
                return Err(());
            }
            self.emitter.add_w(SCRATCH_0, rn, rm, shift::LSL, amount);
            if !load && rt == PC {
                return Err(());
            }
            let target = if rt == PC { SCRATCH_6 } else { rt };
            self.access(load, size, signed, target, SCRATCH_0);
            if rt == PC {
                if size != 4 {
                    return Err(());
                }
                emit_exit_to(&mut self.emitter, SCRATCH_6);
                return Ok(Flow::End);
            }
            return Ok(Flow::Next);
        }
        Err(())
    }

    fn data_register(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let op1 = (first_half >> 4) & 0xF;
        let op2 = (second_half >> 4) & 0xF;
        let (rn, rd, rm) = (first_half & 0xF, (second_half >> 8) & 0xF, second_half & 0xF);
        if second_half & 0xF000 != 0xF000 || rd == PC || rm == PC {
            return Err(());
        }
        if op1 & 0b1000 == 0 && op2 == 0 {
            // LSL/LSR/ASR/ROR(S) Rd, Rn, Rm
            let kind = (op1 >> 1) & 3;
            let set_flags = op1 & 1 == 1;
            if rn == PC {
                return Err(());
            }
            self.shift_register(SCRATCH_6, rn, rm, kind, set_flags);
            self.emitter.mov_w(rd, SCRATCH_6);
            if set_flags {
                let keep = self.emitter.label();
                let done = self.emitter.label();
                self.emitter.cbnz_w_to(SCRATCH_4, keep);
                self.set_nz_carry(rd, SCRATCH_3);
                self.emitter.branch_to(done);
                self.emitter.bind(keep);
                self.set_nz(rd);
                self.emitter.bind(done);
            }
            return Ok(Flow::Next);
        }
        if op1 & 0b1000 == 0 && op2 & 0b1000 == 0b1000 {
            // extends (with optional add), rotation 0/8/16/24
            let rotation = ((second_half >> 4) & 3) * 8;
            if rotation == 0 {
                self.emitter.mov_w(SCRATCH_2, rm);
            } else {
                self.emitter.ror_w_imm(SCRATCH_2, rm, rotation);
            }
            match op1 {
                0b0000 => self.emitter.sxth_w(SCRATCH_2, SCRATCH_2),
                0b0001 => self.emitter.uxth_w(SCRATCH_2, SCRATCH_2),
                0b0100 => self.emitter.sxtb_w(SCRATCH_2, SCRATCH_2),
                0b0101 => self.emitter.uxtb_w(SCRATCH_2, SCRATCH_2),
                // SXTB16/UXTB16, SXTAB16/UXTAB16: two halfwords
                0b0010 | 0b0011 => {
                    let add = if rn == PC { None } else { Some(rn) };
                    self.emitter
                        .extend_bytes16(rd, add, SCRATCH_2, op1 == 0b0010, SCRATCH_3, SCRATCH_4);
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
        if op1 & 0b1000 == 0b1000 && op2 & 0b1000 == 0 {
            // Parallel addition and subtraction (signed/unsigned normal, saturating, halving).
            if rn == PC || rd == SP || rn == SP || rm == SP {
                return Err(());
            }
            let shape = match op1 & 7 {
                0b000 => ParallelShape::Add8,
                0b001 => ParallelShape::Add16,
                0b010 => ParallelShape::AddSubExchange,
                0b100 => ParallelShape::Sub8,
                0b101 => ParallelShape::Sub16,
                0b110 => ParallelShape::SubAddExchange,
                _ => return Err(()),
            };
            let prefix = match op2 & 7 {
                0b000 => ParallelPrefix::Signed,
                0b001 => ParallelPrefix::SignedSaturating,
                0b010 => ParallelPrefix::SignedHalving,
                0b100 => ParallelPrefix::Unsigned,
                0b101 => ParallelPrefix::UnsignedSaturating,
                0b110 => ParallelPrefix::UnsignedHalving,
                _ => return Err(()),
            };
            self.parallel_arithmetic(prefix, shape, rd, rn, rm);
            return Ok(Flow::Next);
        }
        if op1 & 0b1100 == 0b1000 && op2 & 0b1100 == 0b1000 {
            // Misc: QADD/QSUB/QDADD/QDSUB, REV/REV16/RBIT/REVSH, SEL, CLZ.
            match (op1 & 3, op2 & 3) {
                (0b00, operation) => {
                    if rn == PC || rd == SP || rn == SP || rm == SP {
                        return Err(());
                    }
                    // Thumb-2 T1 computes `Rm +/- (2*)Rn` like ARM, with bit 1 = subtract and bit 0 = double.
                    self.saturating_add_sub(rd, rm, rn, (operation & 2) != 0, (operation & 1) != 0);
                }
                (0b01, 0b00) => self.emitter.rev_w(rd, rm),
                (0b01, 0b01) => self.emitter.rev16_w(rd, rm),
                (0b01, 0b10) => self.emitter.rbit_w(rd, rm),
                (0b01, 0b11) => {
                    self.emitter.rev16_w(rd, rm);
                    self.emitter.sxth_w(rd, rd);
                }
                (0b10, 0b00) => {
                    if rn == PC || rd == SP || rn == SP || rm == SP {
                        return Err(());
                    }
                    self.select_bytes(rd, rn, rm);
                }
                (0b11, 0b00) => self.emitter.clz_w(rd, rm),
                _ => return Err(()),
            }
            return Ok(Flow::Next);
        }
        Err(())
    }

    fn coprocessor(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        // MRC p15, 0, Rt, c13, c0, 3: read TPIDRURO (bionic's thread pointer).
        if first_half == 0xEE1D && second_half & 0x0FFF == 0x0F70 {
            let rt = (second_half >> 12) & 0xF;
            if rt == PC {
                return Err(());
            }
            self.emitter.ldr_w_off(rt, host::STATE, offsets::TLS);
            return Ok(Flow::Next);
        }
        if let Some(kind) = cp15_barrier((first_half << 16) | second_half) {
            self.barrier(kind);
            return Ok(Flow::Next);
        }
        if first_half & 0xEF00 == 0xEF00 {
            // Advanced SIMD data processing: 111U 1111 is ARM's 1111 001U
            return self
                .neon_data(0xF200_0000 | (((first_half >> 12) & 1) << 24) | ((first_half & 0xFF) << 16) | second_half);
        }
        if first_half & 0xFC00 == 0xEC00 {
            // VFP: the ARM encoding with condition 1110
            return self.vfp((first_half << 16) | second_half);
        }
        Err(())
    }
}
