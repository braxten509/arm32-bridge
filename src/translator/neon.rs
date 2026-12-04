//! Advanced SIMD (NEON) translator: FPCR mode switching, vector helpers, and unary/shift/permute ops.
//!
//! Used by `super::arm` (`arm_unconditional`) and `super::thumb_decode_wide` (`coprocessor`),
//! paired with `super::neon_operations` for three-register, scalar, and load/store forms.
//! Uses `crate::translator::emit::{simd, Reg}` and `Translator`'s `emitter`.
//!
//! Guest `d(n)` is half of `v(n/2)` and `q(n)` is all of `v(n)`. NEON floating-point ops run
//! with host FPCR in the standard flush-to-zero mode (`fp_mode(true)`), while VFP ops restore
//! the guest's FPSCR control bits (`fp_mode(false)`).
//!
//! Main parts, in order: scratch constants, FPCR mode helpers, vector read/write helpers,
//! `neon_data` dispatch, table lookup, extract, duplicate, modified immediate, shifts, and
//! two-register misc/narrow/permute ops.

use super::neon_operations::expand_simd_immediate;
use super::{host, offsets, Flow, Result, Translator};
use super::{SCRATCH_0, SCRATCH_1};
use crate::translator::emit::{simd, Reg};
use crate::translator::{FPSCR_CONTROL, FPSCR_STANDARD};

// Scratch vector registers (never guest registers).
pub(super) const VECTOR_0: Reg = 16;
pub(super) const VECTOR_1: Reg = 17;
pub(super) const VECTOR_2: Reg = 18;
pub(super) const VECTOR_3: Reg = 19;

impl Translator {
    /// Makes host FPCR match NEON (`true`) or VFP (`false`) floating point.
    pub(super) fn fp_mode(&mut self, neon: bool) {
        if self.neon_fp != neon {
            self.set_fp_mode(neon);
        }
    }

    /// Sets host FPCR for NEON or VFP whatever the tracked mode is (after
    /// conditional code, when the mode depends on whether it ran).
    pub(super) fn set_fp_mode(&mut self, neon: bool) {
        if neon {
            self.emitter.mov_w_imm(SCRATCH_0, FPSCR_STANDARD);
        } else {
            self.emitter.ldr_w_off(SCRATCH_0, host::STATE, offsets::FPSCR);
            self.emitter.and_w_imm(SCRATCH_0, SCRATCH_0, FPSCR_CONTROL, SCRATCH_1);
        }
        self.emitter.msr_fpcr(SCRATCH_0);
        self.neon_fp = neon;
        self.emitter.vfp_restore = neon;
    }

    /// A host register holding guest d(index) in its low half, or guest q(index/2).
    pub(super) fn vector_read(&mut self, wide: bool, index: u32, scratch: Reg) -> Reg {
        if wide || index.is_multiple_of(2) {
            index / 2
        } else {
            self.emitter.dup_element(true, scratch, index / 2, 1);
            scratch
        }
    }

    /// Where to compute a result for guest register `dest` (finish with `vector_write`).
    pub(super) fn vector_target(wide: bool, dest: u32) -> Reg {
        if wide {
            dest / 2
        } else {
            VECTOR_0
        }
    }

    pub(super) fn vector_write(&mut self, wide: bool, dest: u32, value: Reg) {
        if wide {
            if value != dest / 2 {
                self.emitter.mov_vector(dest / 2, value);
            }
        } else {
            self.emitter.ins_element(true, dest / 2, dest % 2, value, 0);
        }
    }

    /// Advanced SIMD data processing (ARM encoding 1111 001U ...).
    pub(super) fn neon_data(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1;
        if bit(23) == 0 {
            self.neon_three_same(word)
        } else if bit(4) == 1 && (word >> 19) & 7 == 0 && bit(7) == 0 {
            self.neon_modified_immediate(word)
        } else if bit(4) == 1 {
            self.neon_shift(word)
        } else if bit(6) == 0 && (word >> 20) & 3 != 3 {
            self.neon_three_different(word)
        } else if bit(6) == 1 && (word >> 20) & 3 != 3 {
            self.neon_by_scalar(word)
        } else if (word >> 20) & 3 == 3 && bit(24) == 0 {
            self.neon_extract(word)
        } else if (word >> 20) & 3 == 3 && bit(11) == 0 {
            self.neon_two_misc(word)
        } else if (word >> 20) & 3 == 3 && (word >> 10) & 3 == 0b10 {
            self.neon_table(word)
        } else if (word >> 20) & 3 == 3 && (word >> 8) & 0xF == 0b1100 && bit(7) == 0 {
            self.neon_duplicate(word)
        } else {
            Err(())
        }
    }

    /// VTBL / VTBX Dd, {Dn - Dn+len}, Dm: ARM64 TBL / TBX over a copy of the table in
    /// VECTOR_2-VECTOR_3 (TBL takes whole 16-byte registers in a row).
    fn neon_table(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1;
        let dest = (bit(22) << 4) | ((word >> 12) & 0xF);
        let first = (bit(7) << 4) | ((word >> 16) & 0xF);
        let second = (bit(5) << 4) | (word & 0xF);
        let (count, extend) = (((word >> 8) & 3) + 1, bit(6) == 1);
        if first + count > 32 {
            return Err(()); // unpredictable
        }
        for i in 0..count {
            self.emitter
                .ins_element(true, VECTOR_2 + i / 2, i % 2, (first + i) / 2, (first + i) % 2);
        }
        let mut index = self.vector_read(false, second, VECTOR_1);
        if count % 2 == 1 {
            // The copy has 8 more bytes than the table: indexes past the table must stay
            // out of range (0 for VTBL, Dd's byte for VTBX), so they become 0xFF.
            self.emitter.movi_bytes(false, VECTOR_0, 8 * count);
            self.emitter.simd3(0x2E20_3C00, false, 0, VECTOR_0, index, VECTOR_0); // cmhs: index >= table size
            self.emitter.simd3(simd::ORR, false, 0, VECTOR_1, index, VECTOR_0);
            index = VECTOR_1;
        }
        if extend {
            let vd = self.vector_read(false, dest, VECTOR_0);
            if vd != VECTOR_0 {
                self.emitter.mov_vector(VECTOR_0, vd);
            }
        }
        self.emitter
            .table_lookup(extend, VECTOR_0, VECTOR_2, count.div_ceil(2), index);
        self.vector_write(false, dest, VECTOR_0);
        Ok(Flow::Next)
    }

    /// VEXT: bytes from the pair Vm:Vn starting at byte imm4.
    fn neon_extract(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1;
        let wide = bit(6) == 1;
        let dest = (bit(22) << 4) | ((word >> 12) & 0xF);
        let first = (bit(7) << 4) | ((word >> 16) & 0xF);
        let second = (bit(5) << 4) | (word & 0xF);
        let bytes = (word >> 8) & 0xF;
        if (wide && (dest | first | second) & 1 == 1) || (!wide && bytes >= 8) {
            return Err(());
        }
        let vn = self.vector_read(wide, first, VECTOR_1);
        let vm = self.vector_read(wide, second, VECTOR_2);
        let target = Self::vector_target(wide, dest);
        self.emitter.ext(wide, target, vn, vm, bytes);
        self.vector_write(wide, dest, target);
        Ok(Flow::Next)
    }

    /// VDUP (scalar): one element copied to every lane.
    fn neon_duplicate(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1;
        let wide = bit(6) == 1;
        let dest = (bit(22) << 4) | ((word >> 12) & 0xF);
        let second = (bit(5) << 4) | (word & 0xF);
        let imm4 = (word >> 16) & 0xF;
        let (size, index) = match imm4 {
            _ if imm4 & 1 == 1 => (0, imm4 >> 1),
            _ if imm4 & 3 == 2 => (1, imm4 >> 2),
            _ if imm4 & 7 == 4 => (2, imm4 >> 3),
            _ => return Err(()),
        };
        if wide && dest & 1 == 1 {
            return Err(());
        }
        let lane = (second % 2) * (8 >> size) + index;
        let target = Self::vector_target(wide, dest);
        self.emitter.dup_lanes(wide, size, target, second / 2, lane);
        self.vector_write(wide, dest, target);
        Ok(Flow::Next)
    }

    /// One register and a modified immediate: VMOV, VMVN, VORR, VBIC (immediate).
    fn neon_modified_immediate(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1;
        let wide = bit(6) == 1;
        let dest = (bit(22) << 4) | ((word >> 12) & 0xF);
        if wide && dest & 1 == 1 {
            return Err(());
        }
        let (op, cmode) = (bit(5), (word >> 8) & 0xF);
        let imm8 = (bit(24) << 7) | (((word >> 16) & 7) << 4) | (word & 0xF);
        let Some(value) = expand_simd_immediate(op, cmode, imm8) else {
            return Err(());
        };
        // cmode 0xx1 / 10x1 are VORR (op 0) and VBIC (op 1); the rest move.
        let combine = cmode & 1 == 1 && cmode < 0b1100;
        let value = if !combine && op == 1 && cmode != 0b1110 {
            !value
        } else {
            value
        };
        self.emitter.mov_x_imm(SCRATCH_0, value);
        if !combine {
            if wide {
                self.emitter.ins_general(true, dest / 2, 0, SCRATCH_0);
                self.emitter.ins_general(true, dest / 2, 1, SCRATCH_0);
            } else {
                self.emitter.ins_general(true, dest / 2, dest % 2, SCRATCH_0);
            }
            return Ok(Flow::Next);
        }
        self.emitter.ins_general(true, VECTOR_1, 0, SCRATCH_0);
        self.emitter.ins_general(true, VECTOR_1, 1, SCRATCH_0);
        let vd = self.vector_read(wide, dest, VECTOR_2);
        let target = Self::vector_target(wide, dest);
        self.emitter.simd3(
            if op == 0 { simd::ORR } else { simd::BIC },
            wide,
            0,
            target,
            vd,
            VECTOR_1,
        );
        self.vector_write(wide, dest, target);
        Ok(Flow::Next)
    }

    /// Two registers and a shift amount: VSHR, VSRA, VRSHR, VRSRA, VSRI, VSHL, VSLI,
    /// VQSHL/VQSHLU, the narrowing shifts, VSHLL / VMOVL and VCVT (fixed point).
    fn neon_shift(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1;
        let dest = (bit(22) << 4) | ((word >> 12) & 0xF);
        let second = (bit(5) << 4) | (word & 0xF);
        let imm6 = (word >> 16) & 0x3F;
        let (kind, unsigned, long, wide_bit) = ((word >> 8) & 0xF, bit(24), bit(7) == 1, bit(6) == 1);
        // ARM64 immh:immb is L:imm6 for every form: both store 2*esize - shift for right
        // shifts and esize + shift for left shifts (esize the narrow size when narrowing).
        let imm7 = (bit(7) << 6) | imm6;
        // U and the ARM64 opcode go in the instruction; U means the same in both.
        let op = |opcode: u32| (unsigned << 29) | (opcode << 11);
        if kind <= 0b0111 {
            // ARM64 opcode is A << 1: SSHR/USHR, SSRA, SRSHR, SRSRA, SRI, SHL/SLI, SQSHLU, SQSHL/UQSHL.
            if (unsigned == 0 && (kind == 0b0100 || kind == 0b0110)) || (wide_bit && (dest | second) & 1 == 1) {
                return Err(()); // VSRI and VQSHLU are U = 1 only; odd Q registers
            }
            let accumulate = matches!(kind, 0b0001 | 0b0011 | 0b0100) || (kind == 0b0101 && unsigned == 1);
            let vm = self.vector_read(wide_bit, second, VECTOR_1);
            let target = Self::vector_target(wide_bit, dest);
            if accumulate && !wide_bit {
                let vd = self.vector_read(false, dest, VECTOR_0);
                if vd != VECTOR_0 {
                    self.emitter.mov_vector(VECTOR_0, vd);
                }
            }
            self.emitter.shift_immediate(op(kind << 1), wide_bit, imm7, target, vm);
            self.vector_write(wide_bit, dest, target);
            return Ok(Flow::Next);
        }
        if kind == 0b1000 || kind == 0b1001 {
            // Narrowing: SHRN/RSHRN (U 0) or SQSHRUN/SQRSHRUN (U 1); SQSHRN/UQSHRN, SQRSHRN/UQRSHRN.
            if long || second & 1 == 1 {
                return Err(());
            }
            self.emitter.shift_immediate(
                op(0b10000 | ((kind & 1) << 1) | wide_bit as u32),
                false,
                imm7,
                VECTOR_0,
                second / 2,
            );
            self.vector_write(false, dest, VECTOR_0);
            return Ok(Flow::Next);
        }
        if kind >= 0b1110 {
            // VCVT between F32 and fixed point (imm6 = 64 - fraction bits): SCVTF/UCVTF, FCVTZS/FCVTZU.
            if long || imm6 < 32 || (wide_bit && (dest | second) & 1 == 1) {
                return Err(());
            }
            self.fp_mode(true);
            let vm = self.vector_read(wide_bit, second, VECTOR_1);
            let target = Self::vector_target(wide_bit, dest);
            self.emitter.shift_immediate(
                op(if kind == 0b1110 { 0b11100 } else { 0b11111 }),
                wide_bit,
                imm7,
                target,
                vm,
            );
            self.vector_write(wide_bit, dest, target);
            return Ok(Flow::Next);
        }
        if kind == 0b1010 && !wide_bit && !long {
            // VSHLL #shift (shift < element size) / VMOVL (shift 0): signedness is U.
            if dest & 1 == 1 {
                return Err(());
            }
            let size = match imm6 {
                0b001000..=0b001111 => 0,
                0b010000..=0b011111 => 1,
                0b100000..=0b111111 => 2,
                _ => return Err(()),
            };
            let shift = imm6 - (8 << size);
            let vm = self.vector_read(false, second, VECTOR_1);
            self.emitter.shift_left_long(bit(24) == 0, size, dest / 2, vm, shift);
            return Ok(Flow::Next);
        }
        Err(())
    }

    /// Two registers, miscellaneous: the table entries that map to one ARM64 vector
    /// instruction (VREV, VPADDL/VPADAL, VCLS/VCLZ/VCNT, VMVN, VQABS/VQNEG, compares
    /// with zero, VABS/VNEG, VMOVN/VQMOVN/VQMOVUN, VRECPE/VRSQRTE, VCVT) and the permutes.
    fn neon_two_misc(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1;
        let wide = bit(6) == 1;
        let dest = (bit(22) << 4) | ((word >> 12) & 0xF);
        let second = (bit(5) << 4) | (word & 0xF);
        let (size, opc1, opc2) = ((word >> 18) & 3, (word >> 16) & 3, (word >> 7) & 0xF);
        if opc1 == 0b10 && matches!(opc2, 0b0100 | 0b0101) {
            return self.neon_narrow(word, dest, second, size, opc2);
        }
        if wide && (dest | second) & 1 == 1 {
            return Err(());
        }
        if opc1 == 0b10 && opc2 <= 0b0011 {
            return self.neon_permute(wide, size, opc2, dest, second);
        }
        if opc1 == 0b10 && opc2 == 0b0110 && !wide {
            // VSHLL #esize (shift by the whole element size): ARM64 SHLL, a Q register from a D register.
            if dest & 1 == 1 || size == 3 {
                return Err(());
            }
            let vm = self.vector_read(false, second, VECTOR_1);
            self.emitter.simd2_sized(0x2E21_3800, false, size, dest / 2, vm);
            return Ok(Flow::Next);
        }
        let int = |unsigned: u32, opcode: u32| 0x0E20_0800 | (unsigned << 29) | (opcode << 12);
        let float = |unsigned: u32, opcode: u32| 0x0E20_0800 | (unsigned << 29) | (1 << 23) | (opcode << 12);
        // (instruction, sized, reads Vd, floating point)
        let (op, sized, accumulate, fp) = match (opc1, opc2) {
            (0b00, 0b0000) if size < 3 => (simd::REV64, true, false, false),
            (0b00, 0b0001) if size < 2 => (simd::REV32, true, false, false),
            (0b00, 0b0010) if size == 0 => (simd::REV16, true, false, false),
            (0b00, 0b0100 | 0b0101) if size < 3 => (int(opc2 & 1, 0b00010), true, false, false), // VPADDL
            (0b00, 0b1000) if size < 3 => (int(0, 0b00100), true, false, false),                 // VCLS
            (0b00, 0b1001) if size < 3 => (int(1, 0b00100), true, false, false),                 // VCLZ
            (0b00, 0b1010) if size == 0 => (int(0, 0b00101), true, false, false),                // VCNT
            (0b00, 0b1011) if size == 0 => (simd::NOT, false, false, false),
            (0b00, 0b1100 | 0b1101) if size < 3 => (int(opc2 & 1, 0b00110), true, true, false), // VPADAL
            (0b00, 0b1110 | 0b1111) if size < 3 => (int(opc2 & 1, 0b00111), true, false, false), // VQABS / VQNEG
            (0b01, 0b0000) if size < 3 => (int(0, 0b01000), true, false, false),                // VCGT #0
            (0b01, 0b0001) if size < 3 => (int(1, 0b01000), true, false, false),                // VCGE #0
            (0b01, 0b0010) if size < 3 => (int(0, 0b01001), true, false, false),                // VCEQ #0
            (0b01, 0b0011) if size < 3 => (int(1, 0b01001), true, false, false),                // VCLE #0
            (0b01, 0b0100) if size < 3 => (int(0, 0b01010), true, false, false),                // VCLT #0
            (0b01, 0b0110) if size < 3 => (simd::ABS, true, false, false),
            (0b01, 0b0111) if size < 3 => (simd::NEG, true, false, false),
            (0b01, 0b1000) if size == 2 => (float(0, 0b01100), false, false, true), // VCGT.F32 #0
            (0b01, 0b1001) if size == 2 => (float(1, 0b01100), false, false, true), // VCGE.F32 #0
            (0b01, 0b1010) if size == 2 => (float(0, 0b01101), false, false, true), // VCEQ.F32 #0
            (0b01, 0b1011) if size == 2 => (float(1, 0b01101), false, false, true), // VCLE.F32 #0
            (0b01, 0b1100) if size == 2 => (float(0, 0b01110), false, false, true), // VCLT.F32 #0
            (0b01, 0b1110) if size == 2 => (simd::FABS, false, false, false),
            (0b01, 0b1111) if size == 2 => (simd::FNEG, false, false, false),
            (0b11, 0b1000) if size == 2 => (float(0, 0b11100), false, false, true), // VRECPE.U32
            (0b11, 0b1010) if size == 2 => (float(0, 0b11101), false, false, true), // VRECPE.F32
            (0b11, 0b1001) if size == 2 => (float(1, 0b11100), false, false, true), // VRSQRTE.U32
            (0b11, 0b1011) if size == 2 => (float(1, 0b11101), false, false, true), // VRSQRTE.F32
            // VCVT: 00 F32.S32, 01 F32.U32, 10 S32.F32, 11 U32.F32 (toward zero).
            (0b11, 0b1100..=0b1111) if size == 2 => (
                [simd::SCVTF, simd::UCVTF, simd::FCVTZS, simd::FCVTZU][(opc2 & 3) as usize],
                false,
                false,
                true,
            ),
            _ => return Err(()),
        };
        if fp {
            self.fp_mode(true);
        }
        let vm = self.vector_read(wide, second, VECTOR_1);
        let target = Self::vector_target(wide, dest);
        if accumulate && !wide {
            let vd = self.vector_read(false, dest, VECTOR_0);
            if vd != VECTOR_0 {
                self.emitter.mov_vector(VECTOR_0, vd);
            }
        }
        self.emitter
            .simd2_sized(op, wide, if sized { size } else { 0 }, target, vm);
        self.vector_write(wide, dest, target);
        Ok(Flow::Next)
    }

    /// VMOVN / VQMOVUN / VQMOVN: a Q register narrowed into a D register.
    fn neon_narrow(&mut self, word: u32, dest: u32, second: u32, size: u32, opc2: u32) -> Result<Flow> {
        if second & 1 == 1 || size == 3 {
            return Err(());
        }
        let op_bit = (word >> 6) & 1;
        let op = match (opc2, op_bit) {
            (0b0100, 0) => 0x0E20_0800 | (0b10010 << 12),             // VMOVN: XTN
            (0b0100, _) => 0x0E20_0800 | (1 << 29) | (0b10010 << 12), // VQMOVUN: SQXTUN
            (_, 0) => 0x0E20_0800 | (0b10100 << 12),                  // VQMOVN.S: SQXTN
            _ => 0x0E20_0800 | (1 << 29) | (0b10100 << 12),           // VQMOVN.U: UQXTN
        };
        self.emitter.simd2_sized(op, false, size, VECTOR_0, second / 2);
        self.vector_write(false, dest, VECTOR_0);
        Ok(Flow::Next)
    }

    /// VSWP / VTRN / VUZP / VZIP: both registers change.
    fn neon_permute(&mut self, wide: bool, size: u32, kind: u32, dest: u32, second: u32) -> Result<Flow> {
        if dest == second || (kind != 0 && size == 3) || (kind == 0 && size != 0) || (!wide && size == 2 && kind >= 2) {
            return Err(()); // same register (unpredictable) or a size with no such operation
        }
        let vd = self.vector_read(wide, dest, VECTOR_1);
        let vm = self.vector_read(wide, second, VECTOR_2);
        if kind == 0 {
            // Copy both before writing either (a Q source is the guest register itself).
            self.emitter.mov_vector(VECTOR_0, vm);
            self.emitter.mov_vector(VECTOR_3, vd);
        } else {
            let (low, high) = match kind {
                1 => (simd::TRN1, simd::TRN2),
                2 => (simd::UZP1, simd::UZP2),
                _ => (simd::ZIP1, simd::ZIP2),
            };
            self.emitter.simd3(low, wide, size, VECTOR_0, vd, vm);
            self.emitter.simd3(high, wide, size, VECTOR_3, vd, vm);
        }
        self.vector_write(wide, dest, VECTOR_0);
        self.vector_write(wide, second, VECTOR_3);
        Ok(Flow::Next)
    }
}
