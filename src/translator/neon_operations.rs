//! Advanced SIMD (NEON) three-register, scalar-operand, load/store, and immediate helpers.
//!
//! Used by `super::neon` (`neon_data`), `super::arm` (`arm_unconditional`), and
//! `super::thumb_decode_wide` (`thumb32`) for NEON vector math and element/structure memory ops.
//!
//! Uses `super::neon::{VECTOR_0..VECTOR_3}` and `crate::translator::emit::{shift, simd}`.
//!
//! Main parts, in order: three-same ops, three-different-length ops, scalar-element ops,
//! element/structure loads and stores, and modified-immediate expansion.

use super::neon::{VECTOR_0, VECTOR_1, VECTOR_2, VECTOR_3};
use super::{host, Flow, Result, Translator};
use super::{PC, SCRATCH_1, SP};
use crate::translator::emit::{shift, simd};

impl Translator {
    /// Three registers of the same length: the whole integer, logic and F32 table
    /// that maps to an ARM64 vector instruction (operands and lanes match).
    pub(super) fn neon_three_same(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1;
        let wide = bit(6) == 1;
        let dest = (bit(22) << 4) | ((word >> 12) & 0xF);
        let first = (bit(7) << 4) | ((word >> 16) & 0xF);
        let second = (bit(5) << 4) | (word & 0xF);
        if wide && (dest | first | second) & 1 == 1 {
            return Err(()); // undefined
        }
        let size = (word >> 20) & 3;
        let (unsigned, op_bit) = (bit(24), bit(4) == 1);
        let high = bit(21); // F32 forms: picks the variant; bit 20 must be clear
        enum Op {
            Plain(u32, u32),
            /// Shifts by register: VSHL Vd, Vm, Vn shifts Vm (ARM64 shifts the first operand).
            Swapped(u32, u32),
            /// Reads Vd too (VMLA, VABA, VBSL, VFMA, ...).
            Accumulate(u32, u32),
            /// VMLA/VMLS.F32: product rounded, then added to or subtracted from dest.
            MultiplyAccumulate(u32),
            /// VRECPS / VRSQRTS: (2 - a*b) or (3 - a*b) / 2 with the product rounded first.
            Step(bool),
        }
        let int = |opcode: u32| 0x0E20_0400 | (unsigned << 29) | (opcode << 11);
        let float = |unsigned_bit: u32, variant: u32, opcode: u32| {
            0x0E20_0400 | (unsigned_bit << 29) | (variant << 23) | (opcode << 11)
        };
        let group = (word >> 8) & 0xF;
        let is_float = group >= 0b1100;
        if is_float && size & 1 != 0 {
            return Err(()); // F16 / reserved
        }
        let sixty_four_ok = matches!(
            (group, op_bit),
            (0b0000, true) | (0b0010, true) | (0b0100, _) | (0b0101, _) | (0b1000, false)
        );
        if !is_float && group != 0b0001 && size == 3 && !sixty_four_ok {
            return Err(()); // 64-bit lanes (not logic, where size picks the op): only add/sub, saturating add/sub and shifts
        }
        let pairwise = matches!((group, op_bit, unsigned), (0b1010, _, _) | (0b1011, true, 0))
            || (group == 0b1101 && !op_bit && unsigned == 1 && high == 0)
            || (group == 0b1111 && !op_bit && unsigned == 1);
        if pairwise && wide {
            return Err(()); // pairwise operations have no Q form
        }
        let op = match (group, op_bit) {
            (0b0000, false) => Op::Plain(int(0b00000), size), // VHADD
            (0b0000, true) => Op::Plain(int(0b00001), size),  // VQADD
            (0b0001, false) => Op::Plain(int(0b00010), size), // VRHADD
            (0b0001, true) if unsigned == 0 => {
                Op::Plain([simd::AND, simd::BIC, simd::ORR, simd::ORN][size as usize], 0)
            }
            (0b0001, true) if size == 0 => Op::Plain(simd::EOR, 0),
            (0b0001, true) => Op::Accumulate([0, 0x2E60_1C00, 0x2EA0_1C00, 0x2EE0_1C00][size as usize], 0), // VBSL / VBIT / VBIF
            (0b0010, false) => Op::Plain(int(0b00100), size),                                               // VHSUB
            (0b0010, true) => Op::Plain(int(0b00101), size),                                                // VQSUB
            (0b0011, false) => Op::Plain(int(0b00110), size), // VCGT (CMGT / CMHI)
            (0b0011, true) => Op::Plain(int(0b00111), size),  // VCGE (CMGE / CMHS)
            (0b0100, false) => Op::Swapped(int(0b01000), size), // VSHL
            (0b0100, true) => Op::Swapped(int(0b01001), size), // VQSHL
            (0b0101, false) => Op::Swapped(int(0b01010), size), // VRSHL
            (0b0101, true) => Op::Swapped(int(0b01011), size), // VQRSHL
            (0b0110, false) => Op::Plain(int(0b01100), size), // VMAX
            (0b0110, true) => Op::Plain(int(0b01101), size),  // VMIN
            (0b0111, false) => Op::Plain(int(0b01110), size), // VABD
            (0b0111, true) => Op::Accumulate(int(0b01111), size), // VABA
            (0b1000, false) => Op::Plain(int(0b10000), size), // VADD / VSUB
            (0b1000, true) => Op::Plain(int(0b10001), size),  // VTST / VCEQ
            (0b1001, false) => Op::Accumulate(int(0b10010), size), // VMLA / VMLS
            (0b1001, true) if unsigned == 0 || size == 0 => Op::Plain(int(0b10011), size), // VMUL / VMUL.P8
            (0b1010, false) => Op::Plain(int(0b10100), size), // VPMAX
            (0b1010, true) => Op::Plain(int(0b10101), size),  // VPMIN
            (0b1011, false) if size == 1 || size == 2 => Op::Plain(int(0b10110), size), // VQDMULH / VQRDMULH
            (0b1011, true) if unsigned == 0 => Op::Plain(int(0b10111), size), // VPADD
            (0b1100, true) if unsigned == 0 => Op::Accumulate(float(0, high, 0b11001), 0), // VFMA / VFMS
            (0b1101, false) if unsigned == 0 => Op::Plain(float(0, high, 0b11010), 0), // VADD / VSUB.F32
            (0b1101, false) => Op::Plain(float(1, high, 0b11010), 0), // VPADD / VABD.F32
            (0b1101, true) if unsigned == 0 => Op::MultiplyAccumulate(if high == 0 { simd::FADD } else { simd::FSUB }),
            (0b1101, true) if high == 0 => Op::Plain(simd::FMUL, 0),
            (0b1110, false) if unsigned == 0 && high == 0 => Op::Plain(float(0, 0, 0b11100), 0), // VCEQ.F32
            (0b1110, false) if unsigned == 1 => Op::Plain(float(1, high, 0b11100), 0),           // VCGE / VCGT.F32
            (0b1110, true) if unsigned == 1 => Op::Plain(float(1, high, 0b11101), 0),            // VACGE / VACGT
            (0b1111, false) => Op::Plain(float(unsigned, high, 0b11110), 0), // VMAX/VMIN, VPMAX/VPMIN.F32
            (0b1111, true) if unsigned == 0 => Op::Step(high == 1),
            _ => return Err(()),
        };
        if matches!(op, Op::Plain(_, _) | Op::Swapped(_, _) | Op::Accumulate(_, _)) && is_float {
            self.fp_mode(true);
        }
        if matches!(op, Op::MultiplyAccumulate(_) | Op::Step(_)) {
            self.fp_mode(true);
        }
        let vn = self.vector_read(wide, first, VECTOR_1);
        let vm = self.vector_read(wide, second, VECTOR_2);
        let target = Self::vector_target(wide, dest);
        match op {
            Op::Plain(op, size) => self.emitter.simd3(op, wide, size, target, vn, vm),
            Op::Swapped(op, size) => self.emitter.simd3(op, wide, size, target, vm, vn),
            Op::Accumulate(op, size) => {
                if !wide {
                    let vd = self.vector_read(false, dest, VECTOR_0);
                    if vd != VECTOR_0 {
                        self.emitter.mov_vector(VECTOR_0, vd);
                    }
                }
                self.emitter.simd3(op, wide, size, target, vn, vm);
            }
            Op::MultiplyAccumulate(op) => {
                self.emitter.simd3(simd::FMUL, wide, 0, VECTOR_1, vn, vm);
                let vd = self.vector_read(wide, dest, VECTOR_2);
                self.emitter.simd3(op, wide, 0, target, vd, VECTOR_1);
            }
            Op::Step(square_root) => {
                // Unicorn and ARMv7 round the product first; ARM64's FRECPS/FRSQRTS are
                // fused. Use the two-rounding result unless it is NaN (inf * 0, where
                // the fused instruction gives the defined 2.0 / 1.5).
                self.emitter.simd3(simd::FMUL, wide, 0, VECTOR_0, vn, vm);
                self.emitter
                    .fmov_vector_imm(wide, VECTOR_3, if square_root { 0x08 } else { 0x00 }); // 3.0 / 2.0
                self.emitter.simd3(simd::FSUB, wide, 0, VECTOR_0, VECTOR_3, VECTOR_0);
                if square_root {
                    self.emitter.fmov_vector_imm(wide, VECTOR_3, 0x60); // 0.5
                    self.emitter.simd3(simd::FMUL, wide, 0, VECTOR_0, VECTOR_0, VECTOR_3);
                }
                self.emitter
                    .simd3(float(0, square_root as u32, 0b11111), wide, 0, VECTOR_3, vn, vm);
                self.emitter
                    .simd3(float(0, 0, 0b11100), wide, 0, VECTOR_1, VECTOR_0, VECTOR_0); // not NaN: all ones
                self.emitter.simd3(0x2E60_1C00, wide, 0, VECTOR_1, VECTOR_0, VECTOR_3); // bsl
                self.vector_write(wide, dest, VECTOR_1);
                return Ok(Flow::Next);
            }
        }
        self.vector_write(wide, dest, target);
        Ok(Flow::Next)
    }

    /// Three registers of different lengths: VADDL/VADDW, VSUBL/VSUBW, VADDHN/VRADDHN,
    /// VSUBHN/VRSUBHN, VABAL, VABDL, VMLAL/VMLSL, VQDMLAL/VQDMLSL, VMULL (and .P8), VQDMULL.
    /// ARM64's opcode and U are ARMv7's A and U; the 64-bit forms use the low halves.
    pub(super) fn neon_three_different(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1;
        let dest = (bit(22) << 4) | ((word >> 12) & 0xF);
        let first = (bit(7) << 4) | ((word >> 16) & 0xF);
        let second = (bit(5) << 4) | (word & 0xF);
        let (size, kind, unsigned) = ((word >> 20) & 3, (word >> 8) & 0xF, bit(24));
        // (Vd is Q, Vn is Q, Vm is Q)
        let (wide_dest, wide_first, wide_second) = match kind {
            0b0001 | 0b0011 => (true, true, false), // VADDW / VSUBW
            0b0100 | 0b0110 => (false, true, true), // VADDHN / VSUBHN (and rounding)
            0b1001 | 0b1011 | 0b1101 if unsigned == 1 || size == 0 => return Err(()), // VQDMLAL / VQDMLSL / VQDMULL
            0b1110 if unsigned == 1 || size != 0 => return Err(()), // VMULL.P8 only (P64 is ARMv8 crypto)
            0b1111 => return Err(()),
            _ => (true, false, false),
        };
        if (wide_dest && dest & 1 == 1) || (wide_first && first & 1 == 1) || (wide_second && second & 1 == 1) {
            return Err(());
        }
        let vn = self.vector_read(wide_first, first, VECTOR_1);
        let vm = self.vector_read(wide_second, second, VECTOR_2);
        let target = Self::vector_target(wide_dest, dest);
        self.emitter.simd3(
            0x0E20_0000 | (unsigned << 29) | (kind << 12),
            false,
            size,
            target,
            vn,
            vm,
        );
        self.vector_write(wide_dest, dest, target);
        Ok(Flow::Next)
    }

    /// Two registers and a scalar: VMUL, VMLA, VMLS (.F32 and .I16 / .I32) by an element.
    pub(super) fn neon_by_scalar(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1;
        let wide = bit(24) == 1;
        let dest = (bit(22) << 4) | ((word >> 12) & 0xF);
        let first = (bit(7) << 4) | ((word >> 16) & 0xF);
        let size = (word >> 20) & 3;
        let long = match (word >> 8) & 0xF {
            0b0010 => Some((0x0F00_2000, true)),  // VMLAL: SMLAL / UMLAL
            0b0110 => Some((0x0F00_6000, true)),  // VMLSL: SMLSL / UMLSL
            0b1010 => Some((0x0F00_A000, true)),  // VMULL: SMULL / UMULL
            0b0011 => Some((0x0F00_3000, false)), // VQDMLAL: SQDMLAL
            0b0111 => Some((0x0F00_7000, false)), // VQDMLSL: SQDMLSL
            0b1011 => Some((0x0F00_B000, false)), // VQDMULL: SQDMULL
            _ => None,
        };
        if let Some((op, has_unsigned)) = long {
            // Bit 24 is U here (signedness), not Q: a D register widened into the Q register Vd.
            let unsigned = bit(24);
            if (size != 1 && size != 2) || dest & 1 == 1 || (unsigned == 1 && !has_unsigned) {
                return Err(());
            }
            let (second, index) = if size == 2 {
                (word & 0xF, bit(5))
            } else {
                (word & 7, (bit(5) << 1) | bit(3))
            };
            let element = (second % 2) * (8 >> size) + index;
            let vn = self.vector_read(false, first, VECTOR_1);
            self.emitter
                .int_element(op | (unsigned << 29), false, size, dest / 2, vn, second / 2, element);
            return Ok(Flow::Next);
        }
        if wide && (dest | first) & 1 == 1 {
            return Err(()); // undefined
        }
        let integer = match (word >> 8) & 0xF {
            0b1000 => Some((0x0F00_8000, false)), // MUL
            0b0000 => Some((0x2F00_0000, true)),  // MLA
            0b0100 => Some((0x2F00_4000, true)),  // MLS
            0b1100 => Some((0x0F00_C000, false)), // VQDMULH: SQDMULH
            0b1101 => Some((0x0F00_D000, false)), // VQRDMULH: SQRDMULH
            _ => None,
        };
        if let Some((op, accumulate)) = integer {
            if size != 1 && size != 2 {
                return Err(());
            }
            // The scalar is d(Vm)[x]: 32-bit lanes Vm = bits 3-0, x = M; 16-bit lanes Vm = bits 2-0, x = M:bit 3.
            let (second, index) = if size == 2 {
                (word & 0xF, bit(5))
            } else {
                (word & 7, (bit(5) << 1) | bit(3))
            };
            let element = (second % 2) * (8 >> size) + index;
            let vn = self.vector_read(wide, first, VECTOR_1);
            let target = Self::vector_target(wide, dest);
            if accumulate && !wide {
                let vd = self.vector_read(false, dest, VECTOR_0);
                if vd != VECTOR_0 {
                    self.emitter.mov_vector(VECTOR_0, vd);
                }
            }
            self.emitter
                .int_element(op, wide, size, target, vn, second / 2, element);
            self.vector_write(wide, dest, target);
            return Ok(Flow::Next);
        }
        if size != 2 {
            return Err(()); // F32 only
        }
        // 32-bit elements: the scalar is d(Vm)[M].
        let second = word & 0xF;
        let element = (second % 2) * 2 + bit(5);
        let accumulate = match (word >> 8) & 0xF {
            0b1001 => None,
            0b0001 => Some(simd::FADD),
            0b0101 => Some(simd::FSUB),
            _ => return Err(()),
        };
        self.fp_mode(true);
        let vn = self.vector_read(wide, first, VECTOR_1);
        let target = Self::vector_target(wide, dest);
        match accumulate {
            None => self.emitter.fmul_element(wide, target, vn, second / 2, element),
            Some(op) => {
                self.emitter.fmul_element(wide, VECTOR_1, vn, second / 2, element);
                let vd = self.vector_read(wide, dest, VECTOR_2);
                self.emitter.simd3(op, wide, 0, target, vd, VECTOR_1);
            }
        }
        self.vector_write(wide, dest, target);
        Ok(Flow::Next)
    }

    /// Advanced SIMD element and structure loads and stores (ARM 1111 0100 xxx0):
    /// VLD1-VLD4/VST1-VST4 of full structures, single lanes, and VLD1-VLD4 duplicate to all lanes.
    pub(super) fn neon_load_store(&mut self, word: u32) -> Result<Flow> {
        let load = (word >> 21) & 1 == 1;
        let (rn, rm) = ((word >> 16) & 0xF, word & 0xF);
        let dest = (((word >> 22) & 1) << 4) | ((word >> 12) & 0xF);
        if rn == PC {
            return Err(());
        }
        self.emitter.add_x_uxtw(SCRATCH_1, host::MEMORY, rn);
        let bytes = if (word >> 23) & 1 == 0 {
            // VLD2-VLD4 / VST2-VST4: (elements per structure, registers per element, spacing).
            let structures = match (word >> 8) & 0xF {
                0b1000 => Some((2, 1, 1)),
                0b1001 => Some((2, 1, 2)),
                0b0011 => Some((2, 2, 2)),
                0b0100 => Some((3, 1, 1)),
                0b0101 => Some((3, 1, 2)),
                0b0000 => Some((4, 1, 1)),
                0b0001 => Some((4, 1, 2)),
                _ => None,
            };
            if let Some((elements, registers, spacing)) = structures {
                let size = (word >> 6) & 3;
                let last = dest + (elements - 1) * spacing + registers - 1;
                if size == 3 || last >= 32 {
                    return Err(());
                }
                // Element index of every structure goes to D[dest + index*spacing (+1)], here to v(16+index).
                let guest = |element: u32, half: u32| dest + element * spacing + half;
                if !load {
                    for element in 0..elements {
                        for half in 0..registers {
                            let reg = guest(element, half);
                            self.emitter
                                .ins_element(true, VECTOR_0 + element, half, reg / 2, reg % 2);
                        }
                    }
                }
                self.emitter
                    .structures(load, elements, registers == 2, size, VECTOR_0, SCRATCH_1);
                if load {
                    for element in 0..elements {
                        for half in 0..registers {
                            let reg = guest(element, half);
                            self.emitter
                                .ins_element(true, reg / 2, reg % 2, VECTOR_0 + element, half);
                        }
                    }
                }
                let bytes = 8 * elements * registers;
                match rm {
                    PC => {}
                    SP => self.emitter.add_w_imm(rn, rn, bytes),
                    _ => self.emitter.add_w(rn, rn, rm, shift::LSL, 0),
                }
                return Ok(Flow::Next);
            }
            let count = match (word >> 8) & 0xF {
                0b0111 => 1,
                0b1010 => 2,
                0b0110 => 3,
                0b0010 => 4,
                _ => return Err(()),
            };
            if dest + count > 32 {
                return Err(());
            }
            for reg in dest..dest + count {
                if load {
                    self.emitter.ld1_lane(true, reg / 2, reg % 2, SCRATCH_1, true);
                } else {
                    self.emitter.st1_lane(true, reg / 2, reg % 2, SCRATCH_1, true);
                }
            }
            count * 8
        } else if (word >> 10) & 3 == 3 {
            // VLD1-VLD4 single structure duplicated to all lanes of each destination D register.
            if !load {
                return Err(());
            }
            let elements = ((word >> 8) & 3) + 1;
            let raw_size = (word >> 6) & 3;
            let double_step = (word >> 5) & 1 == 1;
            let aligned = (word >> 4) & 1 == 1;
            if elements == 1 {
                if raw_size == 3 || (raw_size == 0 && aligned) || dest + double_step as u32 >= 32 {
                    return Err(());
                }
                self.emitter.ld1r(raw_size, VECTOR_0, SCRATCH_1, false);
                for reg in dest..=dest + double_step as u32 {
                    self.emitter.ins_element(true, reg / 2, reg % 2, VECTOR_0, 0);
                }
                1 << raw_size
            } else {
                let size = match (elements, raw_size, aligned) {
                    (2, 0..=2, _) => raw_size,
                    (3, 0..=2, false) => raw_size,
                    (4, 0..=2, _) => raw_size,
                    // VLD4.32 duplicate-to-all-lanes encodes 128-bit alignment as size = 3, align = 1.
                    (4, 3, true) => 2,
                    _ => return Err(()),
                };
                let spacing = if double_step { 2 } else { 1 };
                if dest + (elements - 1) * spacing >= 32 {
                    return Err(());
                }
                for element in 0..elements {
                    self.emitter.ld1r(size, VECTOR_0, SCRATCH_1, element + 1 < elements);
                    let reg = dest + element * spacing;
                    self.emitter.ins_element(true, reg / 2, reg % 2, VECTOR_0, 0);
                }
                elements << size
            }
        } else {
            // VLD1-VLD4 / VST1-VST4 of one lane (1, 2 or 4 bytes per element).
            let size = (word >> 10) & 3;
            let elements = ((word >> 8) & 3) + 1;
            let index_align = (word >> 4) & 0xF;
            let (index, spacing) = match (elements, size) {
                (1, 0) if index_align & 1 == 0 => (index_align >> 1, 1),
                (1, 1) if index_align & 2 == 0 => (index_align >> 2, 1),
                (1, 2) if index_align & 4 == 0 && matches!(index_align & 3, 0 | 3) => (index_align >> 3, 1),
                (2, 0) => (index_align >> 1, 1),
                (2, 1) => (index_align >> 2, 1 + ((index_align >> 1) & 1)),
                (2, 2) if index_align & 2 == 0 => (index_align >> 3, 1 + ((index_align >> 2) & 1)),
                (3, 0) if index_align & 1 == 0 => (index_align >> 1, 1),
                (3, 1) if index_align & 1 == 0 => (index_align >> 2, 1 + ((index_align >> 1) & 1)),
                (3, 2) if index_align & 3 == 0 => (index_align >> 3, 1 + ((index_align >> 2) & 1)),
                (4, 0) => (index_align >> 1, 1),
                (4, 1) => (index_align >> 2, 1 + ((index_align >> 1) & 1)),
                (4, 2) if index_align & 3 != 3 => (index_align >> 3, 1 + ((index_align >> 2) & 1)),
                _ => return Err(()),
            };
            if dest + (elements - 1) * spacing >= 32 {
                return Err(());
            }
            for element in 0..elements {
                let reg = dest + element * spacing;
                let lane = (reg % 2) * (8 >> size) + index;
                self.emitter
                    .lane_load_store(load, size, reg / 2, lane, SCRATCH_1, element + 1 < elements);
            }
            elements << size
        };
        match rm {
            PC => {}
            SP => self.emitter.add_w_imm(rn, rn, bytes),
            _ => self.emitter.add_w(rn, rn, rm, shift::LSL, 0),
        }
        Ok(Flow::Next)
    }
}

/// AdvSIMDExpandImm: the 64-bit pattern of a NEON modified immediate (None when undefined).
pub(super) fn expand_simd_immediate(op: u32, cmode: u32, imm8: u32) -> Option<u64> {
    let imm8 = imm8 as u64;
    let twice = |word: u64| (word << 32) | word;
    let four = |half: u64| half * 0x0001_0001_0001_0001;
    Some(match cmode >> 1 {
        0b000 => twice(imm8),
        0b001 => twice(imm8 << 8),
        0b010 => twice(imm8 << 16),
        0b011 => twice(imm8 << 24),
        0b100 => four(imm8),
        0b101 => four(imm8 << 8),
        0b110 if cmode & 1 == 0 => twice((imm8 << 8) | 0xFF),
        0b110 => twice((imm8 << 16) | 0xFFFF),
        _ => match (cmode & 1, op) {
            (0, 0) => imm8 * 0x0101_0101_0101_0101,
            (0, _) => (0..8).filter(|i| imm8 >> i & 1 == 1).map(|i| 0xFFu64 << (8 * i)).sum(),
            (_, 0) => {
                let (sign, high_bit, rest) = (imm8 >> 7, (imm8 >> 6) & 1, imm8 & 0x3F);
                let exponent_high = if high_bit == 1 { 0b011111 } else { 0b100000 };
                twice((sign << 31) | (exponent_high << 25) | (rest << 19))
            }
            _ => return None,
        },
    })
}
