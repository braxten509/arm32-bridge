//! Narrow 16-bit Thumb instruction decoders (`thumb16`, ALU, special data/branch, and misc).
//!
//! Used by `super::Translator::instruction` when a Thumb halfword does not begin a 32-bit
//! Thumb-2 instruction. Uses `super::{cond, emit_exit, emit_exit_to, exit, shift, sign_extend}`
//! and sibling ALU and memory helpers on `Translator`.
//!
//! Main parts, in order: `thumb16` top-level switch, `thumb16_alu`, `thumb16_special`, and
//! `thumb16_misc`.

use super::{cond, emit_exit, emit_exit_to, exit, shift, sign_extend, Flow, Result, Translator, ZR};
use super::{LR, PC, SCRATCH_0, SCRATCH_1, SCRATCH_3, SCRATCH_4, SCRATCH_5, SCRATCH_6, SP};

impl Translator {
    pub(super) fn thumb16(&mut self, halfword: u32) -> Result<Flow> {
        let set_flags = !self.in_it;
        let low3 = |shift: u32| (halfword >> shift) & 7;
        match halfword >> 10 {
            0b000000..=0b000101 => {
                // LSL/LSR/ASR #imm5
                let (kind, amount, rm, rd) = ((halfword >> 11) & 3, (halfword >> 6) & 0x1F, low3(3), low3(0));
                if kind == shift::LSL && amount == 0 {
                    self.emitter.mov_w(rd, rm);
                    if set_flags {
                        self.set_nz(rd);
                    }
                    return Ok(Flow::Next);
                }
                let carry = self.shift_immediate(rd, rm, kind, amount, set_flags);
                if set_flags {
                    if carry {
                        self.set_nz_carry(rd, SCRATCH_3);
                    } else {
                        self.set_nz(rd);
                    }
                }
                Ok(Flow::Next)
            }
            0b000110 | 0b000111 => {
                // ADD/SUB register or imm3
                let (immediate, subtract) = ((halfword >> 10) & 1 == 1, (halfword >> 9) & 1 == 1);
                let (field, rn, rd) = (low3(6), low3(3), low3(0));
                let emitter = &mut self.emitter;
                match (immediate, subtract, set_flags) {
                    (false, false, true) => emitter.adds_w(rd, rn, field, shift::LSL, 0),
                    (false, false, false) => emitter.add_w(rd, rn, field, shift::LSL, 0),
                    (false, true, true) => emitter.subs_w(rd, rn, field, shift::LSL, 0),
                    (false, true, false) => emitter.sub_w(rd, rn, field, shift::LSL, 0),
                    (true, false, true) => emitter.adds_w_imm(rd, rn, field),
                    (true, false, false) => emitter.add_w_imm(rd, rn, field),
                    (true, true, true) => emitter.subs_w_imm(rd, rn, field),
                    (true, true, false) => emitter.sub_w_imm(rd, rn, field),
                }
                Ok(Flow::Next)
            }
            0b001000..=0b001111 => {
                // MOV/CMP/ADD/SUB imm8
                let (op, rd, imm) = ((halfword >> 11) & 3, low3(8), halfword & 0xFF);
                match op {
                    0 => {
                        self.emitter.mov_w_imm(rd, imm);
                        if set_flags {
                            self.set_nz(rd);
                        }
                    }
                    1 => self.emitter.cmp_w_imm(rd, imm),
                    2 if set_flags => self.emitter.adds_w_imm(rd, rd, imm),
                    2 => self.emitter.add_w_imm(rd, rd, imm),
                    _ if set_flags => self.emitter.subs_w_imm(rd, rd, imm),
                    _ => self.emitter.sub_w_imm(rd, rd, imm),
                }
                Ok(Flow::Next)
            }
            0b010000 => self.thumb16_alu(halfword, set_flags),
            0b010001 => self.thumb16_special(halfword),
            0b010010 | 0b010011 => {
                // LDR literal
                let (rt, imm) = (low3(8), (halfword & 0xFF) * 4);
                self.load_store(true, 4, false, rt, PC, imm, true, false)
            }
            0b010100..=0b010111 => {
                // load/store register offset
                let (op, rm, rn, rt) = ((halfword >> 9) & 7, low3(6), low3(3), low3(0));
                self.emitter.add_w(SCRATCH_0, rn, rm, shift::LSL, 0);
                let (load, size, signed) = match op {
                    0 => (false, 4, false),
                    1 => (false, 2, false),
                    2 => (false, 1, false),
                    3 => (true, 1, true),
                    4 => (true, 4, false),
                    5 => (true, 2, false),
                    6 => (true, 1, false),
                    _ => (true, 2, true),
                };
                self.access(load, size, signed, rt, SCRATCH_0);
                Ok(Flow::Next)
            }
            0b011000..=0b011111 => {
                // STR/LDR(B) imm5
                let (byte, load, imm, rn, rt) = (
                    (halfword >> 12) & 1 == 1,
                    (halfword >> 11) & 1 == 1,
                    (halfword >> 6) & 0x1F,
                    low3(3),
                    low3(0),
                );
                let (size, offset) = if byte { (1, imm) } else { (4, imm * 4) };
                self.load_store(load, size, false, rt, rn, offset, true, false)
            }
            0b100000..=0b100011 => {
                // STRH/LDRH imm5
                let (load, imm, rn, rt) = ((halfword >> 11) & 1 == 1, (halfword >> 6) & 0x1F, low3(3), low3(0));
                self.load_store(load, 2, false, rt, rn, imm * 2, true, false)
            }
            0b100100..=0b100111 => {
                // STR/LDR SP-relative
                let (load, rt, imm) = ((halfword >> 11) & 1 == 1, low3(8), (halfword & 0xFF) * 4);
                self.load_store(load, 4, false, rt, SP, imm, true, false)
            }
            0b101000 | 0b101001 => {
                // ADR
                let (rd, imm) = (low3(8), (halfword & 0xFF) * 4);
                self.emitter.mov_w_imm(rd, (self.pc_value() & !3) + imm);
                Ok(Flow::Next)
            }
            0b101010 | 0b101011 => {
                // ADD Rd, SP, #imm
                let (rd, imm) = (low3(8), (halfword & 0xFF) * 4);
                self.emitter.add_w_imm(rd, SP, imm);
                Ok(Flow::Next)
            }
            0b101100..=0b101111 => self.thumb16_misc(halfword),
            0b110000 | 0b110001 => {
                // STM Rn!, list
                let (rn, list) = (low3(8), halfword & 0xFF);
                self.load_store_multiple(false, rn, list, true, true)
            }
            0b110010 | 0b110011 => {
                // LDM Rn(!), list (writeback unless Rn is in the list)
                let (rn, list) = (low3(8), halfword & 0xFF);
                self.load_store_multiple(true, rn, list, true, list & (1 << rn) == 0)
            }
            0b110100..=0b110111 => {
                // B<c> / UDF / SVC
                let condition = (halfword >> 8) & 0xF;
                if condition == 0xF && !self.in_it {
                    // SVC: a Linux system call (the dispatcher runs it).
                    let next = self.next_pc() | 1;
                    emit_exit(&mut self.emitter, next, exit::SYSCALL);
                    return Ok(Flow::End);
                }
                if condition >= 0xE {
                    return Err(());
                }
                let target = self.pc_value().wrapping_add(sign_extend((halfword & 0xFF) << 1, 9));
                Ok(self.branch(target, condition, true))
            }
            0b111000 | 0b111001 => {
                let target = self.pc_value().wrapping_add(sign_extend((halfword & 0x7FF) << 1, 12));
                Ok(self.branch(target, cond::AL, true))
            }
            _ => Err(()),
        }
    }

    fn thumb16_alu(&mut self, halfword: u32, set_flags: bool) -> Result<Flow> {
        let (op, rm, rdn) = ((halfword >> 6) & 0xF, (halfword >> 3) & 7, halfword & 7);
        match op {
            0x0 => {
                self.emitter.and_w(rdn, rdn, rm, shift::LSL, 0);
                if set_flags {
                    self.set_nz(rdn);
                }
            }
            0x1 => {
                self.emitter.eor_w(rdn, rdn, rm, shift::LSL, 0);
                if set_flags {
                    self.set_nz(rdn);
                }
            }
            0x2 | 0x3 | 0x4 | 0x7 => {
                let kind = match op {
                    0x2 => shift::LSL,
                    0x3 => shift::LSR,
                    0x4 => shift::ASR,
                    _ => shift::ROR,
                };
                self.shift_register(SCRATCH_6, rdn, rm, kind, set_flags);
                self.emitter.mov_w(rdn, SCRATCH_6);
                if set_flags {
                    // amount 0 keeps C: use the current C instead of the shifter's.
                    let keep = self.emitter.label();
                    let done = self.emitter.label();
                    self.emitter.cbnz_w_to(SCRATCH_4, keep);
                    self.set_nz_carry(rdn, SCRATCH_3);
                    self.emitter.branch_to(done);
                    self.emitter.bind(keep);
                    self.set_nz(rdn);
                    self.emitter.bind(done);
                }
            }
            0x5 if set_flags => self.emitter.adcs_w(rdn, rdn, rm),
            0x5 => self.emitter.adc_w(rdn, rdn, rm),
            0x6 if set_flags => self.emitter.sbcs_w(rdn, rdn, rm),
            0x6 => self.emitter.sbc_w(rdn, rdn, rm),
            0x8 => {
                self.emitter.and_w(SCRATCH_6, rdn, rm, shift::LSL, 0);
                self.set_nz(SCRATCH_6);
            }
            0x9 if set_flags => self.emitter.subs_w(rdn, ZR, rm, shift::LSL, 0),
            0x9 => self.emitter.sub_w(rdn, ZR, rm, shift::LSL, 0),
            0xA => self.emitter.cmp_w(rdn, rm),
            0xB => self.emitter.adds_w(ZR, rdn, rm, shift::LSL, 0),
            0xC => {
                self.emitter.orr_w(rdn, rdn, rm, shift::LSL, 0);
                if set_flags {
                    self.set_nz(rdn);
                }
            }
            0xD => {
                self.emitter.mul_w(rdn, rdn, rm);
                if set_flags {
                    self.set_nz(rdn);
                }
            }
            0xE => {
                self.emitter.bic_w(rdn, rdn, rm, shift::LSL, 0);
                if set_flags {
                    self.set_nz(rdn);
                }
            }
            _ => {
                self.emitter.mvn_w(rdn, rm);
                if set_flags {
                    self.set_nz(rdn);
                }
            }
        }
        Ok(Flow::Next)
    }

    fn thumb16_special(&mut self, halfword: u32) -> Result<Flow> {
        let op = (halfword >> 8) & 3;
        let rd = ((halfword >> 4) & 8) | (halfword & 7);
        let rm = (halfword >> 3) & 0xF;
        match op {
            0 => {
                // ADD Rd, Rm (no flags)
                let source = self.read(rm, SCRATCH_1);
                if rd == PC {
                    let pc = self.read(PC, SCRATCH_0);
                    self.emitter.add_w(SCRATCH_6, pc, source, shift::LSL, 0);
                    self.emitter.orr_w_imm(SCRATCH_6, SCRATCH_6, 1, SCRATCH_5);
                    emit_exit_to(&mut self.emitter, SCRATCH_6);
                    return Ok(Flow::End);
                }
                let dest = self.read(rd, SCRATCH_0);
                self.emitter.add_w(rd, dest, source, shift::LSL, 0);
                Ok(Flow::Next)
            }
            1 => {
                let first = self.read(rd, SCRATCH_0);
                let second = self.read(rm, SCRATCH_1);
                self.emitter.cmp_w(first, second);
                Ok(Flow::Next)
            }
            2 => {
                // MOV Rd, Rm (no flags)
                let source = self.read(rm, SCRATCH_1);
                if rd == PC {
                    self.emitter.orr_w_imm(SCRATCH_6, source, 1, SCRATCH_5);
                    emit_exit_to(&mut self.emitter, SCRATCH_6);
                    return Ok(Flow::End);
                }
                self.emitter.mov_w(rd, source);
                Ok(Flow::Next)
            }
            _ => {
                // BX / BLX Rm
                let link = (halfword >> 7) & 1 == 1;
                if rm == PC {
                    if link {
                        return Err(()); // unpredictable
                    }
                    // BX PC: switch to the ARM code right after this word-aligned pair
                    let target = self.pc_value() & !3;
                    emit_exit(&mut self.emitter, target, exit::JUMP);
                    return Ok(Flow::End);
                }
                self.emitter.mov_w(SCRATCH_6, rm);
                if link {
                    self.emitter.mov_w_imm(LR, self.next_pc() | 1);
                }
                emit_exit_to(&mut self.emitter, SCRATCH_6);
                Ok(Flow::End)
            }
        }
    }

    fn thumb16_misc(&mut self, halfword: u32) -> Result<Flow> {
        match (halfword >> 5) & 0x7F {
            0b0000000..=0b0000011 => {
                self.emitter.add_w_imm(SP, SP, (halfword & 0x7F) * 4);
                Ok(Flow::Next)
            }
            0b0000100..=0b0000111 => {
                self.emitter.sub_w_imm(SP, SP, (halfword & 0x7F) * 4);
                Ok(Flow::Next)
            }
            0b0001000..=0b0001111 | 0b0011000..=0b0011111 | 0b1001000..=0b1001111 | 0b1011000..=0b1011111 => {
                // CBZ / CBNZ
                let nonzero = (halfword >> 11) & 1 == 1;
                let rn = halfword & 7;
                let offset = (((halfword >> 9) & 1) << 6) | (((halfword >> 3) & 0x1F) << 1);
                let target = self.pc_value() + offset;
                let skip = self.emitter.label();
                if nonzero {
                    self.emitter.cbz_w_to(rn, skip);
                } else {
                    self.emitter.cbnz_w_to(rn, skip);
                }
                emit_exit(&mut self.emitter, target | 1, exit::JUMP);
                self.emitter.bind(skip);
                let next = self.next_pc();
                emit_exit(&mut self.emitter, next | 1, exit::JUMP);
                Ok(Flow::End)
            }
            0b0010000..=0b0010111 => {
                let (rm, rd) = ((halfword >> 3) & 7, halfword & 7);
                match (halfword >> 6) & 3 {
                    0 => self.emitter.sxth_w(rd, rm),
                    1 => self.emitter.sxtb_w(rd, rm),
                    2 => self.emitter.uxth_w(rd, rm),
                    _ => self.emitter.uxtb_w(rd, rm),
                }
                Ok(Flow::Next)
            }
            0b0100000..=0b0101111 => {
                // PUSH {list, lr?}
                let list = (halfword & 0xFF) | (((halfword >> 8) & 1) << LR);
                self.load_store_multiple(false, SP, list, false, true)
            }
            0b1010000..=0b1010011 | 0b1010110..=0b1010111 => {
                let (rm, rd) = ((halfword >> 3) & 7, halfword & 7);
                match (halfword >> 6) & 3 {
                    0 => self.emitter.rev_w(rd, rm),
                    1 => self.emitter.rev16_w(rd, rm),
                    3 => {
                        // REVSH
                        self.emitter.rev16_w(rd, rm);
                        self.emitter.sxth_w(rd, rd);
                    }
                    _ => return Err(()),
                }
                Ok(Flow::Next)
            }
            0b1100000..=0b1101111 => {
                // POP {list, pc?}
                let list = (halfword & 0xFF) | (((halfword >> 8) & 1) << PC);
                self.load_store_multiple(true, SP, list, true, true)
            }
            0b1111000..=0b1111111 => {
                // hints (IT is handled earlier): NOP, YIELD, WFE, WFI, SEV
                if (halfword == 0xBF10 || halfword == 0xBF20) && !self.in_it {
                    let next = self.next_pc() | 1;
                    emit_exit(&mut self.emitter, next, exit::YIELD);
                    Ok(Flow::End)
                } else if halfword & 0xF == 0 {
                    Ok(Flow::Next)
                } else {
                    Err(())
                }
            }
            _ => Err(()),
        }
    }
}
