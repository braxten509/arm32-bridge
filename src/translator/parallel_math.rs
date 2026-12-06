//! ARMv7 and Thumb-2 parallel arithmetic, saturating math, byte select, and dual-multiply emitters.
//!
//! Used by `super::arm`, `super::arm_memory`, `super::thumb_decode_wide`, and
//! `super::thumb_multiply` through methods on `Translator`. Uses `super::{host, offsets, shift,
//! Reg, Translator, ZR}` and the scratch registers `SCRATCH_0..SCRATCH_6`.
//!
//! All sequences use pure ARM64 integer instructions so host `NZCV` (guest flags) and host
//! `FPSR.QC` (guest VFP/NEON cumulative saturation) are never disturbed. `APSR.Q` (bit 27) and
//! `APSR.GE[3:0]` (bits 19:16) are read and updated in `offsets::CPSR_OTHER` exactly per ARMv7.
//!
//! Main parts, in order: parallel prefix/shape enums, parallel add/sub/exchange emitter,
//! `SEL`, scalar saturating `QADD`/`QSUB`/`QDADD`/`QDSUB`, `USAD8`/`USADA8`, dual multiplies
//! (`SMLAD`/`SMLSD`/`SMUAD`/`SMUSD`), and lane/saturation helpers.

use super::{host, offsets, shift, Reg, Translator, ZR};
use super::{SCRATCH_0, SCRATCH_1, SCRATCH_2, SCRATCH_3, SCRATCH_4, SCRATCH_5, SCRATCH_6};

const CPSR_SATURATION_BIT: u32 = 1 << 27;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ParallelPrefix {
    Signed,
    SignedSaturating,
    SignedHalving,
    Unsigned,
    UnsignedSaturating,
    UnsignedHalving,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ParallelShape {
    Add16,
    Sub16,
    AddSubExchange,
    SubAddExchange,
    Add8,
    Sub8,
}

impl Translator {
    /// Emits all 36 ARMv7/Thumb-2 parallel 8-bit and 16-bit add/sub/exchange instructions.
    ///
    /// Normal (`S*`/`U*`) forms update `APSR.GE[3:0]` in `offsets::CPSR_OTHER`. Saturating
    /// (`Q*`/`UQ*`) and halving (`SH*`/`UH*`) forms leave `GE`, `Q`, `NZCV`, and `FPSR` unchanged.
    pub(super) fn parallel_arithmetic(
        &mut self,
        prefix: ParallelPrefix,
        shape: ParallelShape,
        rd: u32,
        rn: u32,
        rm: u32,
    ) {
        let updates_ge = matches!(prefix, ParallelPrefix::Signed | ParallelPrefix::Unsigned);
        if updates_ge {
            self.emitter.mov_w_imm(SCRATCH_1, 0);
        }
        match shape {
            ParallelShape::Add16 => {
                self.parallel_lane(prefix, 16, 0, 0, 0, false, 0b0011, rn, rm);
                self.parallel_lane(prefix, 16, 16, 16, 16, false, 0b1100, rn, rm);
            }
            ParallelShape::Sub16 => {
                self.parallel_lane(prefix, 16, 0, 0, 0, true, 0b0011, rn, rm);
                self.parallel_lane(prefix, 16, 16, 16, 16, true, 0b1100, rn, rm);
            }
            ParallelShape::AddSubExchange => {
                // ASX: low = Rn[15:0] - Rm[31:16], high = Rn[31:16] + Rm[15:0].
                self.parallel_lane(prefix, 16, 0, 0, 16, true, 0b0011, rn, rm);
                self.parallel_lane(prefix, 16, 16, 16, 0, false, 0b1100, rn, rm);
            }
            ParallelShape::SubAddExchange => {
                // SAX: low = Rn[15:0] + Rm[31:16], high = Rn[31:16] - Rm[15:0].
                self.parallel_lane(prefix, 16, 0, 0, 16, false, 0b0011, rn, rm);
                self.parallel_lane(prefix, 16, 16, 16, 0, true, 0b1100, rn, rm);
            }
            ParallelShape::Add8 | ParallelShape::Sub8 => {
                let subtract = shape == ParallelShape::Sub8;
                for lane in 0..4u32 {
                    let lsb = lane * 8;
                    self.parallel_lane(prefix, 8, lsb, lsb, lsb, subtract, 1 << lane, rn, rm);
                }
            }
        }
        if updates_ge {
            self.emitter.ldr_w_off(SCRATCH_5, host::STATE, offsets::CPSR_OTHER);
            self.emitter.bfi_w(SCRATCH_5, SCRATCH_1, 16, 4);
            self.emitter.store_w_off(SCRATCH_5, host::STATE, offsets::CPSR_OTHER);
        }
        self.emitter.mov_w(rd, SCRATCH_0);
    }

    /// `SEL Rd, Rn, Rm`: picks each byte from `Rn` where `APSR.GE[i] == 1`, else from `Rm`.
    pub(super) fn select_bytes(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emitter.ldr_w_off(SCRATCH_0, host::STATE, offsets::CPSR_OTHER);
        self.emitter.sbfx_w(SCRATCH_1, SCRATCH_0, 16, 1);
        for lane in 1..4u32 {
            self.emitter.sbfx_w(SCRATCH_2, SCRATCH_0, 16 + lane, 1);
            self.emitter.bfi_w(SCRATCH_1, SCRATCH_2, lane * 8, 8);
        }
        self.emitter.and_w(SCRATCH_2, rn, SCRATCH_1, shift::LSL, 0);
        self.emitter.bic_w(SCRATCH_3, rm, SCRATCH_1, shift::LSL, 0);
        self.emitter.orr_w(rd, SCRATCH_2, SCRATCH_3, shift::LSL, 0);
    }

    /// Scalar saturating `QADD`, `QSUB`, `QDADD`, and `QDSUB`: `Rm +/- (2*)Rn` saturated to `i32`.
    ///
    /// Sets `APSR.Q` (bit 27 in `offsets::CPSR_OTHER`) if either the doubling step or final
    /// addition/subtraction saturates. Never touches host `NZCV` or `FPSR`.
    pub(super) fn saturating_add_sub(&mut self, rd: u32, rm: u32, rn: u32, subtract: bool, double_rn: bool) {
        self.emitter.sxtw_x(SCRATCH_0, rm);
        self.emitter.sxtw_x(SCRATCH_1, rn);
        if double_rn {
            self.emitter.add_x(SCRATCH_1, SCRATCH_1, SCRATCH_1);
            self.saturate_signed32_x(SCRATCH_1);
            self.emitter.sxtw_x(SCRATCH_1, SCRATCH_1);
        }
        if subtract {
            self.emitter.sub_x(SCRATCH_0, SCRATCH_0, SCRATCH_1);
        } else {
            self.emitter.add_x(SCRATCH_0, SCRATCH_0, SCRATCH_1);
        }
        self.saturate_signed32_x(SCRATCH_0);
        self.emitter.mov_w(rd, SCRATCH_0);
    }

    /// `USAD8` / `USADA8`: sum of four unsigned byte absolute differences, plus optional `Ra`.
    pub(super) fn unsigned_sum_abs_diff(&mut self, rd: u32, rn: u32, rm: u32, ra: Option<u32>) {
        match ra {
            Some(accumulator) => self.emitter.mov_w(SCRATCH_0, accumulator),
            None => self.emitter.mov_w_imm(SCRATCH_0, 0),
        }
        for lane in 0..4u32 {
            let lsb = lane * 8;
            self.emitter.ubfx_w(SCRATCH_1, rn, lsb, 8);
            self.emitter.ubfx_w(SCRATCH_2, rm, lsb, 8);
            self.emitter.sub_w(SCRATCH_1, SCRATCH_1, SCRATCH_2, shift::LSL, 0);
            self.emitter.asr_w_imm(SCRATCH_2, SCRATCH_1, 31);
            self.emitter.eor_w(SCRATCH_1, SCRATCH_1, SCRATCH_2, shift::LSL, 0);
            self.emitter.sub_w(SCRATCH_1, SCRATCH_1, SCRATCH_2, shift::LSL, 0);
            self.emitter.add_w(SCRATCH_0, SCRATCH_0, SCRATCH_1, shift::LSL, 0);
        }
        self.emitter.mov_w(rd, SCRATCH_0);
    }

    /// `SMLAD{X}`, `SMLSD{X}`, `SMUAD{X}`, and `SMUSD{X}`: dual 16x16 signed multiply-add/sub.
    ///
    /// Wraps `Rd` modulo `2^32` and sets `APSR.Q` on signed 32-bit overflow (`SMUSD` cannot
    /// overflow and leaves `APSR.Q` unchanged).
    pub(super) fn dual_multiply(&mut self, rd: u32, rn: u32, rm: u32, ra: Option<u32>, subtract: bool, exchange: bool) {
        self.emitter.sxth_w(SCRATCH_0, rn);
        self.emitter.asr_w_imm(SCRATCH_1, rn, 16);
        if exchange {
            self.emitter.asr_w_imm(SCRATCH_2, rm, 16);
            self.emitter.sxth_w(SCRATCH_3, rm);
        } else {
            self.emitter.sxth_w(SCRATCH_2, rm);
            self.emitter.asr_w_imm(SCRATCH_3, rm, 16);
        }
        self.emitter.smaddl(SCRATCH_4, SCRATCH_0, SCRATCH_2, ZR);
        self.emitter.smaddl(SCRATCH_5, SCRATCH_1, SCRATCH_3, ZR);
        if subtract {
            self.emitter.sub_x(SCRATCH_4, SCRATCH_4, SCRATCH_5);
        } else {
            self.emitter.add_x(SCRATCH_4, SCRATCH_4, SCRATCH_5);
        }
        if let Some(accumulator) = ra {
            self.emitter.sxtw_x(SCRATCH_5, accumulator);
            self.emitter.add_x(SCRATCH_4, SCRATCH_4, SCRATCH_5);
        }
        if !subtract || ra.is_some() {
            self.emitter.sxtw_x(SCRATCH_5, SCRATCH_4);
            self.emitter.eor_x(SCRATCH_5, SCRATCH_5, SCRATCH_4);
            let in_range = self.emitter.label();
            self.emitter.cbz_x_to(SCRATCH_5, in_range);
            self.set_saturation_flag();
            self.emitter.bind(in_range);
        }
        self.emitter.mov_w(rd, SCRATCH_4);
    }

    #[allow(clippy::too_many_arguments)]
    fn parallel_lane(
        &mut self,
        prefix: ParallelPrefix,
        width: u32,
        dest_lsb: u32,
        rn_lsb: u32,
        rm_lsb: u32,
        subtract: bool,
        ge_mask: u32,
        rn: u32,
        rm: u32,
    ) {
        let signed_inputs = matches!(
            prefix,
            ParallelPrefix::Signed | ParallelPrefix::SignedSaturating | ParallelPrefix::SignedHalving
        );
        if signed_inputs {
            self.emitter.sbfx_w(SCRATCH_2, rn, rn_lsb, width);
            self.emitter.sbfx_w(SCRATCH_3, rm, rm_lsb, width);
        } else {
            self.emitter.ubfx_w(SCRATCH_2, rn, rn_lsb, width);
            self.emitter.ubfx_w(SCRATCH_3, rm, rm_lsb, width);
        }
        if subtract {
            self.emitter.sub_w(SCRATCH_4, SCRATCH_2, SCRATCH_3, shift::LSL, 0);
        } else {
            self.emitter.add_w(SCRATCH_4, SCRATCH_2, SCRATCH_3, shift::LSL, 0);
        }

        match prefix {
            ParallelPrefix::Signed => {
                let negative = self.emitter.label();
                self.emitter.tbnz_to(SCRATCH_4, 31, negative);
                self.emitter.orr_w_imm(SCRATCH_1, SCRATCH_1, ge_mask, SCRATCH_5);
                self.emitter.bind(negative);
            }
            ParallelPrefix::Unsigned => {
                let clear_ge = self.emitter.label();
                if subtract {
                    self.emitter.tbnz_to(SCRATCH_4, 31, clear_ge);
                } else {
                    self.emitter.tbz_to(SCRATCH_4, width, clear_ge);
                }
                self.emitter.orr_w_imm(SCRATCH_1, SCRATCH_1, ge_mask, SCRATCH_5);
                self.emitter.bind(clear_ge);
            }
            ParallelPrefix::SignedSaturating => {
                self.saturate_lane(SCRATCH_4, true, width);
            }
            ParallelPrefix::UnsignedSaturating => {
                self.saturate_lane(SCRATCH_4, false, width);
            }
            ParallelPrefix::SignedHalving | ParallelPrefix::UnsignedHalving => {
                self.emitter.asr_w_imm(SCRATCH_4, SCRATCH_4, 1);
            }
        }

        if dest_lsb == 0 {
            if width == 16 {
                self.emitter.uxth_w(SCRATCH_0, SCRATCH_4);
            } else {
                self.emitter.uxtb_w(SCRATCH_0, SCRATCH_4);
            }
        } else {
            self.emitter.bfi_w(SCRATCH_0, SCRATCH_4, dest_lsb, width);
        }
    }

    /// Clamps 32-bit signed `value` to signed or unsigned `width`-bit lane without touching `Q`/`NZCV`/`FPSR`.
    fn saturate_lane(&mut self, value: Reg, signed: bool, width: u32) {
        if signed {
            self.emitter.sbfx_w(SCRATCH_5, value, 0, width);
            self.emitter.eor_w(SCRATCH_5, SCRATCH_5, value, shift::LSL, 0);
        } else {
            self.emitter.lsr_w_imm(SCRATCH_5, value, width);
        }
        let in_range = self.emitter.label();
        self.emitter.cbz_w_to(SCRATCH_5, in_range);
        let max_value = if signed {
            (1u32 << (width - 1)) - 1
        } else {
            (1u32 << width) - 1
        };
        self.emitter.mov_w_imm(SCRATCH_6, max_value);
        if signed {
            self.emitter.eor_w(value, SCRATCH_6, value, shift::ASR, 31);
        } else {
            self.emitter.bic_w(value, SCRATCH_6, value, shift::ASR, 31);
        }
        self.emitter.bind(in_range);
    }

    /// Clamps 64-bit signed `value` into `[i32::MIN, i32::MAX]`, setting `APSR.Q` on saturation.
    fn saturate_signed32_x(&mut self, value: Reg) {
        self.emitter.sxtw_x(SCRATCH_5, value);
        self.emitter.eor_x(SCRATCH_5, SCRATCH_5, value);
        let in_range = self.emitter.label();
        self.emitter.cbz_x_to(SCRATCH_5, in_range);
        self.emitter.lsr_x_imm(SCRATCH_5, value, 63);
        self.emitter.mov_w_imm(value, 0x7FFF_FFFF);
        self.emitter.add_w(value, value, SCRATCH_5, shift::LSL, 0);
        self.set_saturation_flag();
        self.emitter.bind(in_range);
    }

    fn set_saturation_flag(&mut self) {
        self.emitter.ldr_w_off(SCRATCH_5, host::STATE, offsets::CPSR_OTHER);
        self.emitter
            .orr_w_imm(SCRATCH_5, SCRATCH_5, CPSR_SATURATION_BIT, SCRATCH_6);
        self.emitter.store_w_off(SCRATCH_5, host::STATE, offsets::CPSR_OTHER);
    }
}
