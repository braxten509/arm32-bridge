//! ARM (A32) instruction translator: entry loop, data processing, multiply, sync, and misc ops.
//!
//! Used by `super::engine` (through `thumb::translate_arm_copy`) when a guest PC has bit 0 clear.
//! Uses `Translator` helpers from `super`, `super::arm_memory`, `super::neon`, and `super::vfp`.
//!
//! Main parts, in order: `translate` / `translate_copy`, ARM opcode mapper, condition wrapper,
//! unconditional/body dispatch, data processing, wide moves/hints, multiplies, sync, and misc.

use super::{
    cond, emit_exit, emit_exit_to, exit, shift, sign_extend, Block, Flow, GuestMem, Operand, Reg, Result, Translator,
};
use super::{LR, MAX_INSTRUCTIONS, PC, SCRATCH_0, SCRATCH_1, SCRATCH_2, SCRATCH_3, SCRATCH_4, SCRATCH_5, SCRATCH_6};

/// Translates the ARM block starting at `start` (4-byte aligned).
pub fn translate(mem: GuestMem, start: u32) -> Block {
    translate_copy(mem, start, Vec::new()).0
}

/// Like `translate`, reading instructions from `copy` (see `thumb::translate_copy`).
pub fn translate_copy(mem: GuestMem, start: u32, copy: Vec<u8>) -> (Block, Vec<u8>, bool) {
    let mut translator = Translator::new(mem, start, false, copy);
    translator.emitter.block_start = start;
    if let Some(word) = super::fence_prefix() {
        translator.emitter.emit(word);
    }
    let end;
    loop {
        if translator.count >= MAX_INSTRUCTIONS {
            emit_exit(&mut translator.emitter, translator.pc, exit::JUMP);
            end = translator.pc;
            break;
        }
        let checkpoint = translator.emitter.checkpoint();
        let word = translator.fetch_u32(translator.pc);
        match translator.arm_instruction(word) {
            Ok(Flow::Next) => {
                translator.pc += 4;
                translator.count += 1;
            }
            Ok(Flow::End) => {
                end = translator.pc + 4;
                break;
            }
            Err(()) => {
                translator.emitter.rollback(checkpoint);
                emit_exit(&mut translator.emitter, translator.pc, exit::FALLBACK | (1 << 8));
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

/// The ARM data-processing opcodes in the Thumb-2 numbering `data_processing` uses.
/// Returns (opcode, rd, rn) with rd = PC for the compare forms and rn = PC for MOV/MVN.
fn data_opcode(op: u32, rd: u32, rn: u32) -> Option<(u32, u32, u32)> {
    Some(match op {
        0b0000 => (0b0000, rd, rn),             // AND
        0b0001 => (0b0100, rd, rn),             // EOR
        0b0010 => (0b1101, rd, rn),             // SUB
        0b0011 => (0b1110, rd, rn),             // RSB
        0b0100 => (0b1000, rd, rn),             // ADD
        0b0101 => (0b1010, rd, rn),             // ADC
        0b0110 => (0b1011, rd, rn),             // SBC
        0b1000 => (0b0000, PC, rn),             // TST
        0b1001 => (0b0100, PC, rn),             // TEQ
        0b1010 => (0b1101, PC, rn),             // CMP
        0b1011 => (0b1000, PC, rn),             // CMN
        0b1100 if rn != PC => (0b0010, rd, rn), // ORR (rn = PC would read as MOV)
        0b1101 => (0b0010, rd, PC),             // MOV
        0b1110 => (0b0001, rd, rn),             // BIC
        0b1111 => (0b0011, rd, PC),             // MVN
        _ => return None,                       // RSC, ORR with the PC
    })
}

impl Translator {
    fn arm_instruction(&mut self, word: u32) -> Result<Flow> {
        let condition = word >> 28;
        if condition == 0xF {
            return self.arm_unconditional(word);
        }
        if (word >> 24) & 0xF == 0b1010 {
            // B<c>
            let target = self.pc_value().wrapping_add(sign_extend((word & 0xFF_FFFF) << 2, 26));
            return Ok(self.branch(target, condition, false));
        }
        if condition == cond::AL {
            return self.arm_body(word);
        }
        let skip = self.emitter.label();
        self.emitter.branch_cond_to(cond::invert(condition), skip);
        let fp_mode = self.neon_fp;
        let flow = self.arm_body(word)?;
        self.emitter.bind(skip);
        if flow == Flow::Next && self.neon_fp != fp_mode {
            // The mode changed only if the instruction ran.
            let neon = self.neon_fp;
            self.set_fp_mode(neon);
        }
        if flow == Flow::End {
            // The body branched when the condition held; otherwise continue after it.
            let next = self.next_pc();
            emit_exit(&mut self.emitter, next, exit::JUMP);
        }
        Ok(flow)
    }

    fn arm_unconditional(&mut self, word: u32) -> Result<Flow> {
        if word & 0x0C10_F000 == 0x0410_F000 {
            // PLD / PLDW / PLI: hints
            return Ok(Flow::Next);
        }
        if word & 0xFFFF_FF00 == 0xF57F_F000 && matches!((word >> 4) & 0xF, 4..=6) {
            // DSB / DMB / ISB
            self.barrier((word >> 4) & 0xF);
            return Ok(Flow::Next);
        }
        if word == 0xF57F_F01F {
            self.clear_exclusive();
            return Ok(Flow::Next);
        }
        if word >> 25 == 0b111_1001 {
            return self.neon_data(word);
        }
        if word & 0xFF10_0000 == 0xF400_0000 {
            return self.neon_load_store(word);
        }
        if (word >> 25) & 7 == 0b101 {
            // BLX <imm>: call Thumb code
            let h = (word >> 24) & 1;
            let offset = sign_extend(((word & 0xFF_FFFF) << 2) | (h << 1), 26);
            self.emitter.mov_w_imm(LR, self.next_pc());
            return Ok(self.branch(self.pc_value().wrapping_add(offset), cond::AL, true));
        }
        Err(())
    }

    pub(super) fn arm_body(&mut self, word: u32) -> Result<Flow> {
        match (word >> 25) & 7 {
            0b000 => {
                let low = (word >> 4) & 0xF;
                if low == 0b1001 {
                    if (word >> 24) & 1 == 0 {
                        self.arm_multiply(word)
                    } else {
                        self.arm_synchronization(word)
                    }
                } else if low & 0b1001 == 0b1001 {
                    self.arm_extra_load_store(word)
                } else if (word >> 23) & 3 == 0b10 && (word >> 20) & 1 == 0 {
                    self.arm_misc(word)
                } else {
                    self.arm_data(word)
                }
            }
            0b001 => {
                if (word >> 23) & 3 == 0b10 && (word >> 20) & 1 == 0 {
                    self.arm_move_wide_or_hint(word)
                } else {
                    self.arm_data(word)
                }
            }
            0b010 => self.arm_load_store(word),
            0b011 => {
                if (word >> 4) & 1 == 0 {
                    self.arm_load_store(word)
                } else {
                    self.arm_media(word)
                }
            }
            0b100 => self.arm_multiple(word),
            0b101 => {
                // BL (B is handled before the condition wrapper)
                let target = self.pc_value().wrapping_add(sign_extend((word & 0xFF_FFFF) << 2, 26));
                self.emitter.mov_w_imm(LR, self.next_pc());
                Ok(self.branch(target, cond::AL, false))
            }
            _ => self.arm_coprocessor(word),
        }
    }

    fn arm_data(&mut self, word: u32) -> Result<Flow> {
        let immediate = (word >> 25) & 1 == 1;
        let op = (word >> 21) & 0xF;
        let set_flags = (word >> 20) & 1 == 1;
        let (rn, rd) = ((word >> 16) & 0xF, (word >> 12) & 0xF);
        let compare = (0b1000..=0b1011).contains(&op);
        let register_shift = !immediate && (word >> 4) & 1 == 1;
        let uses_rn = op != 0b1101 && op != 0b1111;
        if register_shift && ((uses_rn && rn == PC) || (!compare && rd == PC)) {
            return Err(()); // unpredictable
        }
        if rd == PC && set_flags && !compare {
            return Err(()); // exception return forms
        }
        // RSC has no Thumb-2 form: it is SBC with the operands swapped (done below).
        let reverse_carry = op == 0b0111;
        let (op, rd, rn) = if reverse_carry {
            (0b1011, rd, rn)
        } else {
            data_opcode(op, rd, rn).ok_or(())?
        };
        let logical = matches!(op, 0b0000..=0b0100);
        let want_carry = set_flags && logical;
        let (operand, carry): (Operand, Option<Reg>) = if immediate {
            let rotation = ((word >> 8) & 0xF) * 2;
            let value = (word & 0xFF).rotate_right(rotation);
            if want_carry && rotation != 0 {
                self.emitter.mov_w_imm(SCRATCH_3, value >> 31);
                (Operand::Imm(value), Some(SCRATCH_3))
            } else {
                (Operand::Imm(value), None)
            }
        } else if (word >> 4) & 1 == 0 {
            let (rm, kind, amount) = (word & 0xF, (word >> 5) & 3, (word >> 7) & 0x1F);
            let source = self.read(rm, SCRATCH_0);
            if kind == shift::LSL && amount == 0 {
                (Operand::Reg(source), None)
            } else if amount != 0 && !want_carry {
                // No shifter carry wanted: ARM64 shifts the operand inside the op.
                (Operand::Shifted(source, kind, amount), None)
            } else {
                let has_carry = self.shift_immediate(SCRATCH_2, source, kind, amount, want_carry);
                (
                    Operand::Reg(SCRATCH_2),
                    if has_carry && want_carry { Some(SCRATCH_3) } else { None },
                )
            }
        } else {
            let (rm, rs) = (word & 0xF, (word >> 8) & 0xF);
            if rm == PC || rs == PC {
                return Err(());
            }
            // Not SCRATCH_2: shift_register keeps the amount there for its carry check.
            self.shift_register(SCRATCH_6, rm, rs, (word >> 5) & 3, want_carry);
            if want_carry {
                // An amount of 0 keeps the current C.
                let shifted = self.emitter.label();
                self.emitter.cbz_w_to(SCRATCH_4, shifted);
                self.emitter.mrs_nzcv(SCRATCH_5);
                self.emitter.ubfx_w(SCRATCH_3, SCRATCH_5, 29, 1);
                self.emitter.bind(shifted);
                (Operand::Reg(SCRATCH_6), Some(SCRATCH_3))
            } else {
                (Operand::Reg(SCRATCH_6), None)
            }
        };
        if reverse_carry {
            let first = self.read(rn, SCRATCH_1);
            let operand = self.operand_register(operand);
            return self.data_processing(op, set_flags, rd, operand, Operand::Reg(first), None);
        }
        self.data_processing(op, set_flags, rd, rn, operand, carry)
    }

    fn arm_move_wide_or_hint(&mut self, word: u32) -> Result<Flow> {
        let rd = (word >> 12) & 0xF;
        let imm16 = ((word >> 4) & 0xF000) | (word & 0xFFF);
        match (word >> 20) & 0xF {
            0b0000 if rd != PC => self.emitter.mov_w_imm(rd, imm16), // MOVW
            0b0100 if rd != PC => self.emitter.emit(0x72A0_0000 | (imm16 << 5) | rd), // MOVT: movk wd, #imm16, lsl 16
            0b0010 if word == 0xE320_F001 || word == 0xE320_F002 => {
                let next = self.next_pc();
                emit_exit(&mut self.emitter, next, exit::YIELD);
                return Ok(Flow::End);
            }
            0b0010 if word & 0x0FFF_FF00 == 0x0320_F000 && word & 0xFF <= 4 => {} // NOP/YIELD/WFE/WFI/SEV
            _ => return Err(()),
        }
        Ok(Flow::Next)
    }

    fn arm_multiply(&mut self, word: u32) -> Result<Flow> {
        let op = (word >> 21) & 7;
        let set_flags = (word >> 20) & 1 == 1;
        let (rd, ra, rm, rn) = ((word >> 16) & 0xF, (word >> 12) & 0xF, (word >> 8) & 0xF, word & 0xF);
        if rd == PC || rm == PC || rn == PC {
            return Err(());
        }
        match op {
            0b000 => self.emitter.mul_w(rd, rn, rm), // MUL (ra should be 0)
            0b001 => {
                if ra == PC {
                    return Err(());
                }
                self.emitter.madd_w(rd, rn, rm, ra); // MLA
            }
            0b011 if !set_flags => {
                if ra == PC {
                    return Err(());
                }
                self.emitter.msub_w(rd, rn, rm, ra); // MLS
            }
            0b010 if !set_flags => {
                // UMAAL: RdHi = bits 19-16, RdLo = bits 15-12
                let (rd_hi, rd_lo) = (rd, ra);
                if rd_lo == PC || rd_lo == rd_hi {
                    return Err(());
                }
                self.multiply_accumulate_accumulate(rd_lo, rd_hi, rn, rm);
                return Ok(Flow::Next);
            }
            0b100..=0b111 if !set_flags => {
                // UMULL / UMLAL / SMULL / SMLAL: RdHi = bits 19-16, RdLo = bits 15-12
                let (rd_hi, rd_lo) = (rd, ra);
                if rd_lo == PC || rd_lo == rd_hi {
                    return Err(());
                }
                self.multiply_long(op >= 0b110, op & 1 == 1, rd_lo, rd_hi, rn, rm);
                return Ok(Flow::Next);
            }
            _ => return Err(()),
        }
        if set_flags {
            self.set_nz(rd);
        }
        Ok(Flow::Next)
    }

    /// LDREX/STREX and their byte/halfword/doubleword forms, and SWP/SWPB.
    fn arm_synchronization(&mut self, word: u32) -> Result<Flow> {
        let (rn, rd, rt) = ((word >> 16) & 0xF, (word >> 12) & 0xF, word & 0xF);
        if (word >> 23) & 1 == 0 {
            // SWP{B} Rt, Rt2, [Rn]: Rt = bits 15-12, Rt2 = bits 3-0
            if word & 0x0FB0_0FF0 != 0x0100_0090 {
                return Err(());
            }
            return self.swap(if (word >> 22) & 1 == 1 { 0 } else { 2 }, rd, rt, rn);
        }
        if (word >> 8) & 0xF != 0xF {
            return Err(());
        }
        let load = (word >> 20) & 1 == 1;
        // 0 word, 1 doubleword, 2 byte, 3 halfword -> size 2, 3, 0, 1
        let size = [2, 3, 0, 1][((word >> 21) & 3) as usize];
        // A doubleword pair starts at an even register below LR.
        let first = if load { rd } else { rt };
        if size == 3 && (first % 2 == 1 || first == LR) {
            return Err(());
        }
        if load {
            // LDREX* Rt (bits 15-12), [Rn]; doubleword: Rt, Rt+1
            self.load_exclusive(size, rd, rd + 1, rn, 0)
        } else {
            // STREX* Rd (bits 15-12), Rt (bits 3-0), [Rn]; doubleword: Rt, Rt+1
            if size == 3 && rd == rt + 1 {
                return Err(());
            }
            self.store_exclusive(size, rd, rt, rt + 1, rn, 0)
        }
    }

    fn arm_misc(&mut self, word: u32) -> Result<Flow> {
        let rm = word & 0xF;
        if word & 0x0FFF_FFF0 == 0x012F_FF10 || word & 0x0FFF_FFF0 == 0x012F_FF30 {
            // BX / BLX Rm
            if rm == PC {
                return Err(());
            }
            self.emitter.mov_w(SCRATCH_6, rm);
            if (word >> 5) & 1 == 1 {
                self.emitter.mov_w_imm(LR, self.next_pc());
            }
            emit_exit_to(&mut self.emitter, SCRATCH_6);
            return Ok(Flow::End);
        }
        if word & 0x0FFF_0FFF == 0x010F_0000 {
            return self.read_apsr((word >> 12) & 0xF); // MRS Rd, APSR
        }
        if word & 0x0FF0_FFF0 == 0x0120_F000 {
            return self.write_apsr(rm, (word >> 16) & 0xF); // MSR APSR_<mask>, Rn
        }
        if word & 0x0FFF_0FF0 == 0x016F_0F10 {
            // CLZ
            let rd = (word >> 12) & 0xF;
            if rd == PC || rm == PC {
                return Err(());
            }
            self.emitter.clz_w(rd, rm);
            return Ok(Flow::Next);
        }
        if word & 0x0F90_0FF0 == 0x0100_0050 {
            // QADD / QSUB / QDADD / QDSUB Rd, Rm, Rn
            let (rn, rd) = ((word >> 16) & 0xF, (word >> 12) & 0xF);
            if rd == PC || rn == PC || rm == PC {
                return Err(());
            }
            let operation = (word >> 21) & 3;
            self.saturating_add_sub(rd, rm, rn, (operation & 1) != 0, (operation & 2) != 0);
            return Ok(Flow::Next);
        }
        if word & 0x0FF0_0090 == 0x0100_0080 || word & 0x0FF0_F090 == 0x0160_0080 {
            // SMLA<x><y> / SMUL<x><y>: N (bit 5) picks Rn's top half, M (bit 6) Rm's.
            let (rd, ra, rs, rn) = ((word >> 16) & 0xF, (word >> 12) & 0xF, (word >> 8) & 0xF, word & 0xF);
            if rd == PC || rn == PC || rs == PC || ra == PC {
                return Err(());
            }
            let accumulate = ((word >> 21) & 3 == 0).then_some(ra);
            self.halfword_multiply(rd, rn, (word >> 5) & 1 == 1, rs, (word >> 6) & 1 == 1, accumulate);
            return Ok(Flow::Next);
        }
        Err(())
    }
}
