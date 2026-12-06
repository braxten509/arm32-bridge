//! Shared multiply, long-multiply, halfword-multiply, and saturation helpers for Thumb and ARM.
//!
//! Used by `super::thumb_decode_wide`, `super::arm`, and `super::arm_memory` via methods on
//! `Translator`. Uses `super::{host, offsets, shift, Flow, Reg, Result, Translator, ZR}`.
//!
//! Main parts, in order: Thumb-2 `multiply` and `long_multiply` decoders, halfword multiply,
//! saturation (`SSAT`/`USAT`/`SSAT16`/`USAT16`), and 64-bit/most-significant multiply helpers.

use super::{host, offsets, shift, Flow, Reg, Result, Translator, ZR};
use super::{PC, SCRATCH_0, SCRATCH_2, SCRATCH_3, SCRATCH_4, SCRATCH_5, SCRATCH_6, SP};

impl Translator {
    pub(super) fn multiply(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let op1 = (first_half >> 4) & 7;
        let op2 = (second_half >> 4) & 3;
        let (rn, ra, rd, rm) = (
            first_half & 0xF,
            (second_half >> 12) & 0xF,
            (second_half >> 8) & 0xF,
            second_half & 0xF,
        );
        if (second_half >> 6) & 3 != 0 || rd == PC || rn == PC || rm == PC {
            return Err(());
        }
        match (op1, op2) {
            (0, 0) => {
                if ra == PC {
                    self.emitter.mul_w(rd, rn, rm);
                } else {
                    self.emitter.madd_w(rd, rn, rm, ra);
                }
            }
            (0, 1) => {
                if ra == PC {
                    return Err(());
                }
                self.emitter.msub_w(rd, rn, rm, ra);
            }
            (0b101, 0) | (0b101, 1) => {
                // SMMUL / SMMLA (R: rounded)
                let accumulate = (ra != PC).then_some(ra);
                self.most_significant_multiply(rd, rn, rm, accumulate, op2 == 1);
            }
            (0b001, _) => {
                // SMUL<x><y> / SMLA<x><y>: N (bit 5) picks Rn's top half, M (bit 4) Rm's.
                let accumulate = (ra != PC).then_some(ra);
                self.halfword_multiply(rd, rn, op2 >> 1 == 1, rm, op2 & 1 == 1, accumulate);
            }
            (0b010, 0) | (0b010, 1) | (0b100, 0) | (0b100, 1) => {
                // SMLAD{X} / SMUAD{X} (op1=010) and SMLSD{X} / SMUSD{X} (op1=100).
                if rd == SP || rn == SP || rm == SP || ra == SP {
                    return Err(());
                }
                let accumulate = (ra != PC).then_some(ra);
                self.dual_multiply(rd, rn, rm, accumulate, op1 == 0b100, op2 == 1);
            }
            (0b111, 0) => {
                // USAD8 (ra=PC) / USADA8.
                if rd == SP || rn == SP || rm == SP || ra == SP {
                    return Err(());
                }
                let accumulate = (ra != PC).then_some(ra);
                self.unsigned_sum_abs_diff(rd, rn, rm, accumulate);
            }
            _ => return Err(()),
        }
        Ok(Flow::Next)
    }

    pub(super) fn long_multiply(&mut self, first_half: u32, second_half: u32) -> Result<Flow> {
        let op1 = (first_half >> 4) & 7;
        let op2 = (second_half >> 4) & 0xF;
        let (rn, rd_lo, rd_hi, rm) = (
            first_half & 0xF,
            (second_half >> 12) & 0xF,
            (second_half >> 8) & 0xF,
            second_half & 0xF,
        );
        if rn == PC || rm == PC || rd_hi == PC {
            return Err(());
        }
        match (op1, op2) {
            (0b001, 0b1111) | (0b011, 0b1111) => {
                // SDIV / UDIV Rd(=rd_hi), Rn, Rm (division by zero gives 0 on both)
                if op1 == 0b001 {
                    self.emitter.sdiv_w(rd_hi, rn, rm);
                } else {
                    self.emitter.udiv_w(rd_hi, rn, rm);
                }
                Ok(Flow::Next)
            }
            (0b000, 0) | (0b010, 0) | (0b100, 0) | (0b110, 0) => {
                // SMULL / UMULL / SMLAL / UMLAL
                if rd_lo == PC || rd_lo == rd_hi {
                    return Err(());
                }
                self.multiply_long(op1 == 0b000 || op1 == 0b100, op1 >= 0b100, rd_lo, rd_hi, rn, rm);
                Ok(Flow::Next)
            }
            (0b110, 0b0110) => {
                // UMAAL
                if rd_lo == PC || rd_lo == rd_hi {
                    return Err(());
                }
                self.multiply_accumulate_accumulate(rd_lo, rd_hi, rn, rm);
                Ok(Flow::Next)
            }
            _ => Err(()),
        }
    }

    /// rd = (16-bit half of rn) * (16-bit half of rm) (+ ra, setting Q on signed overflow).
    /// Computed without touching the host flags, which hold the guest's.
    pub(super) fn halfword_multiply(&mut self, rd: u32, rn: u32, rn_top: bool, rm: u32, rm_top: bool, ra: Option<u32>) {
        let emitter = &mut self.emitter;
        for (target, source, top) in [(SCRATCH_4, rn, rn_top), (SCRATCH_5, rm, rm_top)] {
            if top {
                emitter.asr_w_imm(target, source, 16);
            } else {
                emitter.sxth_w(target, source);
            }
        }
        emitter.mul_w(SCRATCH_4, SCRATCH_4, SCRATCH_5);
        let Some(ra) = ra else {
            emitter.mov_w(rd, SCRATCH_4);
            return;
        };
        emitter.add_w(SCRATCH_5, SCRATCH_4, ra, shift::LSL, 0);
        // Overflow: both inputs differ in sign from the sum.
        emitter.eor_w(SCRATCH_6, SCRATCH_4, SCRATCH_5, shift::LSL, 0);
        emitter.eor_w(SCRATCH_0, ra, SCRATCH_5, shift::LSL, 0);
        emitter.and_w(SCRATCH_6, SCRATCH_6, SCRATCH_0, shift::LSL, 0);
        emitter.lsr_w_imm(SCRATCH_6, SCRATCH_6, 31);
        emitter.ldr_w_off(SCRATCH_0, host::STATE, offsets::CPSR_OTHER);
        emitter.orr_w(SCRATCH_0, SCRATCH_0, SCRATCH_6, shift::LSL, 27);
        emitter.store_w_off(SCRATCH_0, host::STATE, offsets::CPSR_OTHER);
        emitter.mov_w(rd, SCRATCH_5);
    }

    /// SSAT / USAT Rd, #bits, Rn{, LSL/ASR #amount} (ASR #0 = ASR #32): signed `bits` 1-32,
    /// unsigned 0-31.
    pub(super) fn saturate_instruction(
        &mut self,
        rd: u32,
        rn: u32,
        signed: bool,
        bits: u32,
        kind: u32,
        amount: u32,
    ) -> Result<Flow> {
        if rd == PC || rn == PC {
            return Err(());
        }
        let value = if kind == shift::LSL && amount == 0 {
            rn
        } else {
            self.shift_immediate(SCRATCH_2, rn, kind, amount, false);
            SCRATCH_2
        };
        self.saturate(rd, value, signed, bits);
        Ok(Flow::Next)
    }

    /// SSAT16 / USAT16 Rd, #bits, Rn: each signed halfword saturated on its own.
    pub(super) fn saturate_halves_instruction(&mut self, rd: u32, rn: u32, signed: bool, bits: u32) -> Result<Flow> {
        if rd == PC || rn == PC {
            return Err(());
        }
        self.emitter.sxth_w(SCRATCH_2, rn);
        self.emitter.asr_w_imm(SCRATCH_3, rn, 16);
        self.saturate(SCRATCH_2, SCRATCH_2, signed, bits);
        self.saturate(SCRATCH_3, SCRATCH_3, signed, bits);
        self.emitter.bfi_w(SCRATCH_2, SCRATCH_3, 16, 16);
        self.emitter.mov_w(rd, SCRATCH_2);
        Ok(Flow::Next)
    }

    /// rd = value clamped to a signed (`bits` 1-32) or unsigned (0-31) range, setting Q
    /// when it was clamped. Branches with cbz, so the guest flags stay put (uses SCRATCH_0, SCRATCH_4, SCRATCH_6).
    fn saturate(&mut self, rd: Reg, value: Reg, signed: bool, bits: u32) {
        let emitter = &mut self.emitter;
        if signed && bits == 32 {
            emitter.mov_w(rd, value);
            return;
        }
        // SCRATCH_4 = 0 when the value is in range.
        if signed {
            emitter.sbfx_w(SCRATCH_4, value, 0, bits);
            emitter.eor_w(SCRATCH_4, SCRATCH_4, value, shift::LSL, 0);
        } else {
            emitter.lsr_w_imm(SCRATCH_4, value, bits);
        }
        let done = emitter.label();
        emitter.mov_w(rd, value);
        emitter.cbz_w_to(SCRATCH_4, done);
        // Out of range: the bound on the value's side (value asr 31 is 0 or -1).
        let max = if signed {
            (1u32 << (bits - 1)) - 1
        } else {
            (1u32 << bits) - 1
        };
        let bound = if max == 0 {
            ZR
        } else {
            emitter.mov_w_imm(SCRATCH_6, max);
            SCRATCH_6
        };
        if signed {
            emitter.eor_w(rd, bound, value, shift::ASR, 31); // max, or !max = min
        } else {
            emitter.bic_w(rd, bound, value, shift::ASR, 31); // max, or 0
        }
        emitter.ldr_w_off(SCRATCH_0, host::STATE, offsets::CPSR_OTHER);
        emitter.orr_w_imm(SCRATCH_0, SCRATCH_0, 1 << 27, SCRATCH_6);
        emitter.store_w_off(SCRATCH_0, host::STATE, offsets::CPSR_OTHER);
        emitter.bind(done);
    }

    pub(super) fn multiply_accumulate_accumulate(&mut self, rd_lo: u32, rd_hi: u32, rn: u32, rm: u32) {
        self.emitter.mov_w(SCRATCH_4, rd_lo);
        self.emitter.add_x_uxtw(SCRATCH_4, SCRATCH_4, rd_hi);
        self.emitter.umaddl(SCRATCH_4, rn, rm, SCRATCH_4);
        self.emitter.mov_w(rd_lo, SCRATCH_4);
        self.emitter.lsr_x_imm(SCRATCH_4, SCRATCH_4, 32);
        self.emitter.mov_w(rd_hi, SCRATCH_4);
    }

    pub(super) fn most_significant_multiply(&mut self, rd: u32, rn: u32, rm: u32, ra: Option<u32>, round: bool) {
        self.emitter.smaddl(SCRATCH_4, rn, rm, ZR);
        if let Some(ra) = ra {
            self.emitter.mov_w(SCRATCH_5, ra);
            self.emitter.add_x_lsl(SCRATCH_4, SCRATCH_4, SCRATCH_5, 32);
        }
        if round {
            self.emitter.mov_x_imm(SCRATCH_5, 0x8000_0000);
            self.emitter.add_x(SCRATCH_4, SCRATCH_4, SCRATCH_5);
        }
        self.emitter.lsr_x_imm(SCRATCH_4, SCRATCH_4, 32);
        self.emitter.mov_w(rd, SCRATCH_4);
    }

    /// rd_hi:rd_lo = rn * rm (+ rd_hi:rd_lo when accumulating), 64-bit.
    pub(super) fn multiply_long(&mut self, signed: bool, accumulate: bool, rd_lo: u32, rd_hi: u32, rn: u32, rm: u32) {
        if accumulate {
            // SCRATCH_4 = rd_hi:rd_lo
            self.emitter.mov_w(SCRATCH_4, rd_lo);
            self.emitter.orr_x(SCRATCH_4, SCRATCH_4, rd_hi, shift::LSL, 32);
        } else {
            self.emitter.mov_w_imm(SCRATCH_4, 0);
        }
        if signed {
            self.emitter.smaddl(SCRATCH_4, rn, rm, SCRATCH_4);
        } else {
            self.emitter.umaddl(SCRATCH_4, rn, rm, SCRATCH_4);
        }
        self.emitter.mov_w(rd_lo, SCRATCH_4);
        self.emitter.lsr_x_imm(SCRATCH_4, SCRATCH_4, 32);
        self.emitter.mov_w(rd_hi, SCRATCH_4);
    }
}
