//! Shared ALU, flag update, shift, and immediate-expansion helpers for Thumb and ARM.
//!
//! Used by `super::thumb_decode_narrow`, `super::thumb_decode_wide`, `super::arm`, and
//! `super::thumb_multiply` via methods on `Translator`.
//!
//! Uses `super::{emit_exit_to, shift, use_flagm, Flow, Operand, Reg, Result, Translator, ZR}`.
//!
//! Main parts, in order: immediate/sign-extension helpers, N/Z/C flag updates, immediate and
//! register shifts, operand materialization, and shared `data_processing`.

use super::{emit_exit_to, shift, use_flagm, Flow, Operand, Reg, Result, Translator, ZR};
use super::{PC, SCRATCH_0, SCRATCH_1, SCRATCH_2, SCRATCH_3, SCRATCH_4, SCRATCH_5, SCRATCH_6};

/// Decodes a modified immediate (ThumbExpandImm): the value and, for
/// rotated forms, the carry it produces.
pub(super) fn expand_immediate(imm12: u32) -> (u32, Option<bool>) {
    let imm8 = imm12 & 0xFF;
    if imm12 >> 10 == 0 {
        let value = match (imm12 >> 8) & 3 {
            0 => imm8,
            1 => (imm8 << 16) | imm8,
            2 => (imm8 << 24) | (imm8 << 8),
            _ => imm8 * 0x0101_0101,
        };
        (value, None)
    } else {
        let value = (0x80 | (imm12 & 0x7F)).rotate_right(imm12 >> 7);
        (value, Some(value >> 31 == 1))
    }
}

pub(super) fn sign_extend(value: u32, bits: u32) -> u32 {
    let shift = 32 - bits;
    (((value << shift) as i32) >> shift) as u32
}

impl Translator {
    // ---- flags ----

    /// N and Z from `result`; C and V keep their values.
    pub(super) fn set_nz(&mut self, result: Reg) {
        let emitter = &mut self.emitter;
        emitter.mrs_nzcv(SCRATCH_0);
        emitter.tst_w(result, result);
        if use_flagm() {
            emitter.rmif(SCRATCH_0, 28, 0b0011); // C and V back from the saved flags
            return;
        }
        emitter.mrs_nzcv(SCRATCH_1);
        emitter.lsr_w_imm(SCRATCH_0, SCRATCH_0, 28);
        emitter.bfi_w(SCRATCH_1, SCRATCH_0, 28, 2);
        emitter.msr_nzcv(SCRATCH_1);
    }

    /// N and Z from `result`, C from bit 0 of `carry`; V keeps its value.
    pub(super) fn set_nz_carry(&mut self, result: Reg, carry: Reg) {
        let emitter = &mut self.emitter;
        emitter.mrs_nzcv(SCRATCH_0);
        emitter.tst_w(result, result);
        if use_flagm() {
            emitter.rmif(SCRATCH_0, 28, 0b0001); // V back from the saved flags
            emitter.rmif(carry, 63, 0b0010); // C = bit 0 of `carry`
            return;
        }
        emitter.mrs_nzcv(SCRATCH_1);
        emitter.lsr_w_imm(SCRATCH_0, SCRATCH_0, 28);
        emitter.bfi_w(SCRATCH_1, SCRATCH_0, 28, 1);
        emitter.bfi_w(SCRATCH_1, carry, 29, 1);
        emitter.msr_nzcv(SCRATCH_1);
    }

    // ---- shifts (immediate amounts; `kind` 0-3 = LSL LSR ASR ROR, ROR #0 = RRX) ----

    /// result = rm shifted; with `carry_out`, bit 0 of SCRATCH_3 = shifter carry (or
    /// returns false when the carry is the old C flag).
    pub(super) fn shift_immediate(&mut self, result: Reg, rm: Reg, kind: u32, amount: u32, carry_out: bool) -> bool {
        let emitter = &mut self.emitter;
        match (kind, amount) {
            (shift::LSL, 0) => {
                emitter.mov_w(result, rm);
                false
            }
            (shift::LSL, count) => {
                if carry_out {
                    emitter.ubfx_w(SCRATCH_3, rm, 32 - count, 1);
                }
                emitter.lsl_w_imm(result, rm, count);
                true
            }
            (shift::LSR, count) => {
                let count = if count == 0 { 32 } else { count };
                if carry_out {
                    emitter.ubfx_w(SCRATCH_3, rm, count - 1, 1);
                }
                if count == 32 {
                    // 0, but computed from rm: a constant would drop the data
                    // dependency native code keeps (a load addressed with it stays ordered).
                    // Two W shifts, so the upper half of the host register doesn't matter.
                    emitter.lsr_w_imm(result, rm, 31);
                    emitter.lsr_w_imm(result, result, 1);
                } else {
                    emitter.lsr_w_imm(result, rm, count);
                }
                true
            }
            (shift::ASR, count) => {
                let count = if count == 0 { 32 } else { count };
                if carry_out {
                    emitter.ubfx_w(SCRATCH_3, rm, count.min(32) - 1, 1);
                }
                emitter.asr_w_imm(result, rm, count.min(31));
                true
            }
            (_, 0) => {
                // RRX: C:rm >> 1
                emitter.mrs_nzcv(SCRATCH_4);
                if carry_out {
                    emitter.and_w_imm(SCRATCH_3, rm, 1, SCRATCH_5);
                }
                emitter.lsr_w_imm(result, rm, 1);
                emitter.ubfx_w(SCRATCH_4, SCRATCH_4, 29, 1);
                emitter.bfi_w(result, SCRATCH_4, 31, 1);
                true
            }
            (_, count) => {
                emitter.ror_w_imm(result, rm, count);
                if carry_out {
                    emitter.lsr_w_imm(SCRATCH_3, result, 31);
                }
                true
            }
        }
    }

    /// result = rm shifted by the low byte of rs (register-controlled shift).
    /// With `carry_out`, SCRATCH_3 bit 0 = carry and SCRATCH_4 = 1 when the amount was 0.
    pub(super) fn shift_register(&mut self, result: Reg, rm: Reg, rs: Reg, kind: u32, carry_out: bool) {
        // SCRATCH_2 holds the amount until the end (the carry check needs it).
        assert!(result != SCRATCH_2, "shift result would overwrite the amount");
        let emitter = &mut self.emitter;
        emitter.and_w_imm(SCRATCH_2, rs, 0xFF, SCRATCH_5); // amount
        let done = emitter.label();
        match kind {
            shift::LSL | shift::LSR if !carry_out => {
                // 64-bit shift of the zero-extended value covers 0-63; 64+ gives 0:
                // the result is masked with (amount >> 6) - 1 >> 31 (all ones below
                // 64), arithmetic instead of a branch or a flag test (the guest
                // flags live in NZCV), and still computed from the shifted value.
                emitter.mov_w(SCRATCH_6, rm); // zero-extends into x
                if kind == shift::LSL {
                    emitter.lslv_x(SCRATCH_5, SCRATCH_6, SCRATCH_2);
                } else {
                    emitter.lsrv_x(SCRATCH_5, SCRATCH_6, SCRATCH_2);
                }
                emitter.lsr_w_imm(SCRATCH_4, SCRATCH_2, 6);
                emitter.sub_w_imm(SCRATCH_4, SCRATCH_4, 1);
                emitter.and_w(result, SCRATCH_5, SCRATCH_4, shift::ASR, 31);
            }
            shift::LSL | shift::LSR => {
                // 64-bit shift of the zero-extended value covers 0-63; 64+ gives 0.
                emitter.mov_w(SCRATCH_6, rm); // zero-extends into x
                if kind == shift::LSL {
                    emitter.lslv_x(SCRATCH_5, SCRATCH_6, SCRATCH_2);
                } else {
                    emitter.lsl_x_imm(SCRATCH_5, SCRATCH_6, 1); // keep the last bit shifted out at bit 0
                    emitter.lsrv_x(SCRATCH_5, SCRATCH_5, SCRATCH_2);
                }
                let big = emitter.label();
                emitter.lsr_w_imm(SCRATCH_4, SCRATCH_2, 6);
                emitter.cbnz_w_to(SCRATCH_4, big);
                if carry_out {
                    if kind == shift::LSL {
                        emitter.lsr_x_imm(SCRATCH_3, SCRATCH_5, 32);
                    } else {
                        emitter.mov_w(SCRATCH_3, SCRATCH_5);
                    }
                }
                if kind == shift::LSL {
                    emitter.mov_w(result, SCRATCH_5);
                } else {
                    emitter.lsr_x_imm(SCRATCH_5, SCRATCH_5, 1);
                    emitter.mov_w(result, SCRATCH_5);
                }
                emitter.branch_to(done);
                emitter.bind(big);
                // 0, but computed from the shifted value (keeps its data dependency).
                if carry_out {
                    emitter.eor_w(SCRATCH_3, SCRATCH_5, SCRATCH_5, shift::LSL, 0);
                }
                emitter.eor_w(result, SCRATCH_5, SCRATCH_5, shift::LSL, 0);
            }
            shift::ASR => {
                // Amounts of 32+ fill with the sign; carry = bit 31.
                emitter.sxtw_x(SCRATCH_6, rm);
                // asrv uses the amount mod 64; any amount from 32 up fills with
                // the sign. Amounts 64-255 become 61-63 by arithmetic, not a
                // branch or a flag test (the guest flags live in NZCV), so the
                // amount stays a data dependency: SCRATCH_2 |= (0 - (SCRATCH_2 >> 6)) & 63.
                emitter.lsr_w_imm(SCRATCH_4, SCRATCH_2, 6);
                emitter.sub_w(SCRATCH_4, ZR, SCRATCH_4, shift::LSL, 0);
                emitter.and_w_imm(SCRATCH_4, SCRATCH_4, 63, SCRATCH_5);
                emitter.orr_w(SCRATCH_2, SCRATCH_2, SCRATCH_4, shift::LSL, 0);
                if carry_out {
                    emitter.lsl_x_imm(SCRATCH_5, SCRATCH_6, 1);
                    emitter.emit(0x9AC0_2800 | (SCRATCH_2 << 16) | (SCRATCH_5 << 5) | SCRATCH_5); // asrv x
                    emitter.mov_w(SCRATCH_3, SCRATCH_5);
                }
                emitter.emit(0x9AC0_2800 | (SCRATCH_2 << 16) | (SCRATCH_6 << 5) | SCRATCH_6); // asrv x
                emitter.mov_w(result, SCRATCH_6);
            }
            _ => {
                if carry_out {
                    // carry = bit (amount-1) mod 32 of rm = bit 31 of the result
                    emitter.rorv_w(result, rm, SCRATCH_2);
                    emitter.lsr_w_imm(SCRATCH_3, result, 31);
                } else {
                    emitter.rorv_w(result, rm, SCRATCH_2);
                }
            }
        }
        emitter.bind(done);
        if carry_out {
            // SCRATCH_4 = 1 when the amount is 0 (carry unchanged).
            emitter.mov_w_imm(SCRATCH_4, 0);
            let nonzero = emitter.label();
            emitter.cbnz_w_to(SCRATCH_2, nonzero);
            emitter.mov_w_imm(SCRATCH_4, 1);
            emitter.bind(nonzero);
        }
    }

    // ---- data processing ----

    /// The operand as a plain register (a shifted register or a constant is
    /// computed into SCRATCH_2).
    pub(super) fn operand_register(&mut self, operand: Operand) -> Reg {
        match operand {
            Operand::Reg(reg) => reg,
            Operand::Shifted(rm, kind, amount) => {
                self.shift_immediate(SCRATCH_2, rm, kind, amount, false);
                SCRATCH_2
            }
            Operand::Imm(value) => {
                self.emitter.mov_w_imm(SCRATCH_2, value);
                SCRATCH_2
            }
        }
    }

    /// Data-processing ops shared by the 32-bit immediate and shifted-register
    /// forms. `operand` is the second operand; `carry` says where the shifter
    /// carry is (None = keep C). Shifted registers and constants go straight
    /// into the ARM64 instruction where it has a form for them.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn data_processing(
        &mut self,
        op: u32,
        set_flags: bool,
        rd: u32,
        rn: u32,
        operand: Operand,
        carry: Option<Reg>,
    ) -> Result<Flow> {
        // ORR/ORN with rn = PC are MOV/MVN: they don't read it.
        let moves = matches!(op, 0b0010 | 0b0011) && rn == PC;
        let dest = if rd == PC { SCRATCH_6 } else { rd };
        if let (Operand::Imm(value), 0b1000 | 0b1101, PC, false) = (operand, op, rn, set_flags) {
            // PC plus or minus a constant (ARM's ADR) is a constant.
            let pc = self.pc_value();
            self.emitter.mov_w_imm(
                dest,
                if op == 0b1000 {
                    pc.wrapping_add(value)
                } else {
                    pc.wrapping_sub(value)
                },
            );
            if rd == PC {
                if self.thumb {
                    return Err(()); // as below
                }
                emit_exit_to(&mut self.emitter, SCRATCH_6);
                return Ok(Flow::End);
            }
            return Ok(Flow::Next);
        }
        let first = if rn == PC && !moves {
            self.read(PC, SCRATCH_1)
        } else {
            rn
        };
        let logical_flags = |translator: &mut Translator, result: Reg| {
            if set_flags {
                match carry {
                    Some(carry_reg) => translator.set_nz_carry(result, carry_reg),
                    None => translator.set_nz(result),
                }
            }
        };
        // Logical ops (`op` AND BIC ORR ORN EOR = 0-4): ARM64 has every shift
        // (ROR too) and bitmask constants; BIC/ORN take the inverted constant.
        let logical = |translator: &mut Translator, op: u32, dest: Reg, first: Reg, operand: Operand| {
            let emitter = &mut translator.emitter;
            let (rm, kind, amount) = match operand {
                Operand::Imm(value) => {
                    match op {
                        0 => emitter.and_w_imm(dest, first, value, SCRATCH_2),
                        1 => emitter.and_w_imm(dest, first, !value, SCRATCH_2),
                        2 => emitter.orr_w_imm(dest, first, value, SCRATCH_2),
                        3 => emitter.orr_w_imm(dest, first, !value, SCRATCH_2),
                        _ => emitter.eor_w_imm(dest, first, value, SCRATCH_2),
                    }
                    return;
                }
                Operand::Shifted(rm, kind, amount) => (rm, kind, amount),
                Operand::Reg(rm) => (rm, shift::LSL, 0),
            };
            match op {
                0 => emitter.and_w(dest, first, rm, kind, amount),
                1 => emitter.bic_w(dest, first, rm, kind, amount),
                2 => emitter.orr_w(dest, first, rm, kind, amount),
                3 => emitter.orn_w(dest, first, rm, kind, amount),
                _ => emitter.eor_w(dest, first, rm, kind, amount),
            }
        };
        match op {
            0b0000 | 0b0100 if rd == PC && set_flags => {
                // TST / TEQ
                logical(self, op, SCRATCH_6, first, operand);
                logical_flags(self, SCRATCH_6);
                return Ok(Flow::Next);
            }
            0b0000 | 0b0001 | 0b0100 => {
                logical(self, op, dest, first, operand);
                logical_flags(self, dest);
            }
            0b0010 | 0b0011 if moves => {
                // MOV / MVN
                match operand {
                    Operand::Imm(value) => self.emitter.mov_w_imm(dest, if op == 0b0011 { !value } else { value }),
                    Operand::Reg(rm) if op == 0b0010 => self.emitter.mov_w(dest, rm),
                    Operand::Reg(rm) => self.emitter.mvn_w(dest, rm),
                    Operand::Shifted(..) => logical(self, op, dest, ZR, operand),
                }
                logical_flags(self, dest);
            }
            0b0010 | 0b0011 => {
                // ORR / ORN
                logical(self, op, dest, first, operand);
                logical_flags(self, dest);
            }
            0b1000 | 0b1101 => {
                // ADD / CMN, SUB / CMP (rd = PC with flags: compare only)
                let subtract = op == 0b1101;
                let dest = if rd == PC && set_flags { ZR } else { dest };
                match operand {
                    Operand::Imm(value) if set_flags && value < 4096 => {
                        if subtract {
                            self.emitter.subs_w_imm(dest, first, value);
                        } else {
                            self.emitter.adds_w_imm(dest, first, value);
                        }
                    }
                    Operand::Imm(value) if !set_flags => {
                        self.emitter.add_w_any(
                            dest,
                            first,
                            if subtract { value.wrapping_neg() } else { value },
                            SCRATCH_2,
                        );
                    }
                    _ => {
                        let (rm, kind, amount) = match operand {
                            Operand::Shifted(rm, kind, amount) if kind != shift::ROR => (rm, kind, amount),
                            Operand::Reg(rm) => (rm, shift::LSL, 0),
                            _ => (self.operand_register(operand), shift::LSL, 0),
                        };
                        match (subtract, set_flags) {
                            (false, false) => self.emitter.add_w(dest, first, rm, kind, amount),
                            (false, true) => self.emitter.adds_w(dest, first, rm, kind, amount),
                            (true, false) => self.emitter.sub_w(dest, first, rm, kind, amount),
                            (true, true) => self.emitter.subs_w(dest, first, rm, kind, amount),
                        }
                    }
                }
                if rd == PC && set_flags {
                    return Ok(Flow::Next);
                }
            }
            0b1010 => {
                let operand = self.operand_register(operand);
                if set_flags {
                    self.emitter.adcs_w(dest, first, operand);
                } else {
                    self.emitter.adc_w(dest, first, operand);
                }
            }
            0b1011 => {
                let operand = self.operand_register(operand);
                if set_flags {
                    self.emitter.sbcs_w(dest, first, operand);
                } else {
                    self.emitter.sbc_w(dest, first, operand);
                }
            }
            0b1110 => {
                // RSB: operand - first
                let operand = if matches!(operand, Operand::Imm(0)) {
                    ZR
                } else {
                    self.operand_register(operand)
                };
                if set_flags {
                    self.emitter.subs_w(dest, operand, first, shift::LSL, 0);
                } else {
                    self.emitter.sub_w(dest, operand, first, shift::LSL, 0);
                }
            }
            _ => return Err(()),
        }
        if rd == PC {
            if self.thumb {
                return Err(()); // computed jumps with Thumb-2 data ops: rare, leave to Unicorn
            }
            // ARM: the result went to SCRATCH_6; writing the PC interworks like BX.
            emit_exit_to(&mut self.emitter, SCRATCH_6);
            return Ok(Flow::End);
        }
        Ok(Flow::Next)
    }
}
