//! Scalar floating-point (VFP) translator from ARM32/Thumb-2 to ARM64.
//!
//! Used by `super::arm_memory` (`arm_coprocessor`) and `super::thumb_decode_wide` (`coprocessor`),
//! since Thumb-2 and ARM share these encodings and the caller wraps any condition.
//! Uses `crate::translator::emit::{fp, shift, Reg}` and `Translator`'s `emitter`.
//!
//! Guest s/d registers live in lanes of host v0-v15 (`s(n) = v(n/4).s[n%4]`, `d(n) = v(n/2).d[n%2]`).
//! Host scalar ops read lane 0 and clear the upper lanes, so operands are copied into scratch
//! registers (`VECTOR_0..VECTOR_2`) and results are inserted back into their target lane.
//!
//! Main parts, in order: scratch constants, `Fp` lane mapper, data arithmetic, single-operand/compare/convert
//! ops, core-register and FPSCR transfers, and VFP loads/stores/pair moves.

use super::{emit_exit, exit, host, offsets, Flow, Result, Translator};
use super::{PC, SCRATCH_0, SCRATCH_1, SCRATCH_2};
use crate::translator::emit::{fp, shift, Reg};
use crate::translator::{FPSCR_CONTROL, FPSCR_CUMULATIVE, FPSCR_WRITABLE};

// Scratch vector registers (never guest registers).
const VECTOR_0: Reg = 16;
const VECTOR_1: Reg = 17;
const VECTOR_2: Reg = 18;

/// A guest VFP register.
#[derive(Clone, Copy)]
struct Fp {
    double: bool,
    index: u32,
}

impl Fp {
    /// From an encoding's 4-bit field and its extra bit (D, N or M).
    fn decode(double: bool, field: u32, extra: u32) -> Fp {
        Fp {
            double,
            index: if double {
                (extra << 4) | field
            } else {
                (field << 1) | extra
            },
        }
    }

    fn host(self) -> Reg {
        if self.double {
            self.index / 2
        } else {
            self.index / 4
        }
    }

    fn lane(self) -> u32 {
        if self.double {
            self.index % 2
        } else {
            self.index % 4
        }
    }

    fn next(self) -> Fp {
        Fp {
            double: self.double,
            index: self.index + 1,
        }
    }
}

impl Translator {
    /// A host register holding `reg` in lane 0.
    fn fp_read(&mut self, reg: Fp, scratch: Reg) -> Reg {
        if reg.lane() == 0 {
            reg.host()
        } else {
            self.emitter.dup_element(reg.double, scratch, reg.host(), reg.lane());
            scratch
        }
    }

    /// Stores lane 0 of `value` into `reg`.
    fn fp_write(&mut self, reg: Fp, value: Reg) {
        self.emitter.ins_element(reg.double, reg.host(), reg.lane(), value, 0);
    }

    /// A VFP instruction (ARM encoding, condition ignored).
    pub(super) fn vfp(&mut self, word: u32) -> Result<Flow> {
        if (word >> 9) & 7 != 0b101 {
            return Err(());
        }
        match (word >> 24) & 0xF {
            0b1110 if (word >> 4) & 1 == 0 => self.vfp_data(word),
            0b1110 => self.vfp_transfer(word),
            0b1100 | 0b1101 => self.vfp_load_store(word),
            _ => Err(()),
        }
    }

    fn vfp_data(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1;
        let double = bit(8) == 1;
        let dest = Fp::decode(double, (word >> 12) & 0xF, bit(22));
        let first = Fp::decode(double, (word >> 16) & 0xF, bit(7));
        let second = Fp::decode(double, word & 0xF, bit(5));
        let negate = bit(6) == 1;
        let opc1 = (bit(23) << 2) | ((word >> 20) & 3);
        if opc1 == 0b111 {
            return self.vfp_other(word, double, dest, second);
        }
        self.fp_mode(false);
        let vn = self.fp_read(first, VECTOR_0);
        let vm = self.fp_read(second, VECTOR_1);
        match opc1 {
            0b000 | 0b001 => {
                // VMLA, VMLS, VNMLS, VNMLA: (±d) + (±(n*m)), the product rounded first
                self.emitter.fp2(fp::FMUL, double, VECTOR_0, vn, vm);
                if negate {
                    self.emitter.fp1(fp::FNEG, double, VECTOR_0, VECTOR_0);
                }
                let mut vd = self.fp_read(dest, VECTOR_1);
                if opc1 == 0b001 {
                    self.emitter.fp1(fp::FNEG, double, VECTOR_1, vd);
                    vd = VECTOR_1;
                }
                self.emitter.fp2(fp::FADD, double, VECTOR_0, vd, VECTOR_0);
            }
            0b010 => self
                .emitter
                .fp2(if negate { fp::FNMUL } else { fp::FMUL }, double, VECTOR_0, vn, vm),
            0b011 => self
                .emitter
                .fp2(if negate { fp::FSUB } else { fp::FADD }, double, VECTOR_0, vn, vm),
            0b100 if !negate => self.emitter.fp2(fp::FDIV, double, VECTOR_0, vn, vm),
            0b101 | 0b110 => {
                // VFNMA/VFNMS: -d ∓ n*m; VFMA/VFMS: d ± n*m (fused)
                let vd = self.fp_read(dest, VECTOR_2);
                let op = match (opc1, negate) {
                    (0b101, true) => fp::FNMADD,
                    (0b101, false) => fp::FNMSUB,
                    (_, false) => fp::FMADD,
                    (_, true) => fp::FMSUB,
                };
                self.emitter.fp3(op, double, VECTOR_0, vn, vm, vd);
            }
            _ => return Err(()),
        }
        self.fp_write(dest, VECTOR_0);
        Ok(Flow::Next)
    }

    /// VMOV (immediate, register), VABS, VNEG, VSQRT, VCMP, VCVT.
    fn vfp_other(&mut self, word: u32, double: bool, dest: Fp, source: Fp) -> Result<Flow> {
        let opc2 = (word >> 16) & 0xF;
        let op7 = (word >> 7) & 1 == 1;
        if (word >> 6) & 1 == 0 {
            // VMOV immediate: the same 8-bit float encoding as ARM64 FMOV
            let imm8 = ((word >> 12) & 0xF0) | (word & 0xF);
            self.emitter.fmov_imm(double, VECTOR_0, imm8);
            self.fp_write(dest, VECTOR_0);
            return Ok(Flow::Next);
        }
        if (opc2, op7) != (0b0000, false) {
            self.fp_mode(false);
        }
        match (opc2, op7) {
            (0b0000, false) => {
                // VMOV register
                self.emitter
                    .ins_element(double, dest.host(), dest.lane(), source.host(), source.lane());
                return Ok(Flow::Next);
            }
            (0b0000, true) | (0b0001, _) => {
                let op = match (opc2, op7) {
                    (0b0000, _) => fp::FABS,
                    (_, false) => fp::FNEG,
                    _ => fp::FSQRT,
                };
                let vm = self.fp_read(source, VECTOR_1);
                self.emitter.fp1(op, double, VECTOR_0, vm);
                self.fp_write(dest, VECTOR_0);
            }
            (0b0100 | 0b0101, _) => {
                // VCMP{E} with a register or zero: sets FPSCR.NZCV, keeps the guest flags
                let zero = opc2 & 1 == 1;
                let vd = self.fp_read(dest, VECTOR_0);
                let vm = if zero { 0 } else { self.fp_read(source, VECTOR_1) };
                self.emitter.mrs_nzcv(SCRATCH_0);
                self.emitter.fcmp(double, vd, vm, zero, op7);
                self.emitter.mrs_nzcv(SCRATCH_1);
                self.emitter.msr_nzcv(SCRATCH_0);
                self.emitter.ldr_w_off(SCRATCH_2, host::STATE, offsets::FPSCR);
                self.emitter.lsr_w_imm(SCRATCH_1, SCRATCH_1, 28);
                self.emitter.bfi_w(SCRATCH_2, SCRATCH_1, 28, 4);
                self.emitter.store_w_off(SCRATCH_2, host::STATE, offsets::FPSCR);
            }
            (0b0111, true) => {
                // VCVT between double and single
                let converted = Fp::decode(!double, (word >> 12) & 0xF, (word >> 22) & 1);
                let vm = self.fp_read(source, VECTOR_1);
                self.emitter.fp1(
                    if double { fp::FCVT_TO_SINGLE } else { fp::FCVT_TO_DOUBLE },
                    double,
                    VECTOR_0,
                    vm,
                );
                self.fp_write(converted, VECTOR_0);
            }
            (0b1000, _) => {
                // VCVT integer (in a single register) -> float; op7 = signed
                let int_reg = Fp::decode(false, word & 0xF, (word >> 5) & 1);
                self.emitter.umov(false, SCRATCH_0, int_reg.host(), int_reg.lane());
                self.emitter.int_to_float(op7, double, VECTOR_0, SCRATCH_0);
                self.fp_write(dest, VECTOR_0);
            }
            (0b1100 | 0b1101, true) => {
                // VCVT float -> integer, rounding toward zero; opc2 bit 0 = signed
                let int_dest = Fp::decode(false, (word >> 12) & 0xF, (word >> 22) & 1);
                let vm = self.fp_read(source, VECTOR_1);
                self.emitter.float_to_int(opc2 & 1 == 1, double, SCRATCH_0, vm);
                self.emitter
                    .ins_general(false, int_dest.host(), int_dest.lane(), SCRATCH_0);
            }
            (0b1010 | 0b1011 | 0b1110 | 0b1111, _) => {
                // VCVT between float and fixed point, in place in Vd: opc2 bit 2 = to fixed,
                // bit 0 = unsigned; op7 (sx) = 32-bit fixed value, else 16; fbits = size - imm4:i.
                // The fixed value sits in the low 32 bits (a double register: sign/zero extended).
                let (to_fixed, signed) = (opc2 & 0b0100 != 0, opc2 & 1 == 0);
                let size = if op7 { 32 } else { 16 };
                let imm = ((word & 0xF) << 1) | ((word >> 5) & 1);
                if imm > size || (to_fixed && size == 16) {
                    return Err(()); // unpredictable; 16-bit results saturate to 16 bits (left to the fallback)
                }
                let fbits = size - imm;
                if to_fixed {
                    let vd = self.fp_read(dest, VECTOR_1);
                    self.emitter.float_to_fixed(signed, double, SCRATCH_0, vd, fbits);
                    if double && signed {
                        self.emitter.sxtw_x(SCRATCH_0, SCRATCH_0);
                    }
                    self.emitter.ins_general(double, dest.host(), dest.lane(), SCRATCH_0);
                } else {
                    let low = Fp {
                        double: false,
                        index: if double { dest.index * 2 } else { dest.index },
                    };
                    self.emitter.umov(false, SCRATCH_0, low.host(), low.lane());
                    if size == 16 {
                        if signed {
                            self.emitter.sxth_w(SCRATCH_0, SCRATCH_0);
                        } else {
                            self.emitter.uxth_w(SCRATCH_0, SCRATCH_0);
                        }
                    }
                    if fbits == 0 {
                        self.emitter.int_to_float(signed, double, VECTOR_0, SCRATCH_0);
                    } else {
                        self.emitter.fixed_to_float(signed, double, VECTOR_0, SCRATCH_0, fbits);
                    }
                    self.fp_write(dest, VECTOR_0);
                }
            }
            _ => return Err(()), // VCVTR, half precision
        }
        Ok(Flow::Next)
    }

    /// Moves between core registers and VFP registers or FPSCR.
    fn vfp_transfer(&mut self, word: u32) -> Result<Flow> {
        let rt = (word >> 12) & 0xF;
        let to_core = (word >> 20) & 1 == 1;
        if (word >> 8) & 1 == 0 {
            match (word >> 21) & 7 {
                0b000 if word & 0x6F == 0 => {
                    // VMOV Sn <-> Rt
                    if rt == PC {
                        return Err(());
                    }
                    let single = Fp::decode(false, (word >> 16) & 0xF, (word >> 7) & 1);
                    if to_core {
                        self.emitter.umov(false, rt, single.host(), single.lane());
                    } else {
                        self.emitter.ins_general(false, single.host(), single.lane(), rt);
                    }
                    Ok(Flow::Next)
                }
                0b111 if (word >> 16) & 0xF == 1 && word & 0xEF == 0 => {
                    if to_core {
                        self.vmrs(rt);
                    } else {
                        // VMSR FPSCR, Rt. Bits without a function (exception enables) read as zero.
                        // The block ends so the dispatcher sees a new LEN/STRIDE.
                        if rt == PC {
                            return Err(());
                        }
                        self.emitter.and_w_imm(SCRATCH_2, rt, FPSCR_WRITABLE, SCRATCH_1);
                        self.emitter.store_w_off(SCRATCH_2, host::STATE, offsets::FPSCR);
                        self.emitter
                            .and_w_imm(SCRATCH_0, SCRATCH_2, FPSCR_CUMULATIVE, SCRATCH_1);
                        self.emitter.msr_fpsr(SCRATCH_0);
                        self.emitter.and_w_imm(SCRATCH_0, SCRATCH_2, FPSCR_CONTROL, SCRATCH_1);
                        self.emitter.msr_fpcr(SCRATCH_0);
                        self.neon_fp = false;
                        self.emitter.vfp_restore = false;
                        let next = self.next_pc() | self.mode_bit();
                        // Unlinked: the dispatcher checks the new LEN/STRIDE.
                        self.emitter.no_link = true;
                        emit_exit(&mut self.emitter, next, exit::JUMP);
                        self.emitter.no_link = false;
                        return Ok(Flow::End);
                    }
                    Ok(Flow::Next)
                }
                _ => Err(()),
            }
        } else {
            // VMOV.<size> Dd[x], Rt / VMOV.<U|S><size> Rt, Dn[x] with 8-, 16- or 32-bit lanes.
            let (opc1, opc2, unsigned) = ((word >> 21) & 3, (word >> 5) & 3, (word >> 23) & 1 == 1);
            if word & 0xF != 0 || rt == PC {
                return Err(());
            }
            if !to_core && unsigned {
                // VDUP.<size> Qd/Dd, Rt: B (bit 22) and E (bit 5) give the size, bit 21 is Q.
                let (byte_bit, half_bit, wide) = ((word >> 22) & 1, (word >> 5) & 1, (word >> 21) & 1 == 1);
                let size = match (byte_bit, half_bit) {
                    (0, 0) => 2,
                    (0, 1) => 1,
                    (1, 0) => 0,
                    _ => return Err(()),
                };
                let dest = (((word >> 7) & 1) << 4) | ((word >> 16) & 0xF);
                if wide && dest & 1 == 1 {
                    return Err(());
                }
                if wide {
                    self.emitter.dup_general(true, size, dest / 2, rt);
                } else {
                    self.emitter.dup_general(false, size, VECTOR_0, rt);
                    self.emitter.ins_element(true, dest / 2, dest % 2, VECTOR_0, 0);
                }
                return Ok(Flow::Next);
            }
            let (size, index) = if opc1 & 2 != 0 {
                (0, ((opc1 & 1) << 2) | opc2)
            } else if opc2 & 1 != 0 {
                (1, ((opc1 & 1) << 1) | (opc2 >> 1))
            } else if opc2 == 0 && !unsigned {
                (2, opc1 & 1)
            } else {
                return Err(());
            };
            let dest = Fp::decode(true, (word >> 16) & 0xF, (word >> 7) & 1);
            let lane = dest.lane() * (8 >> size) + index;
            if to_core {
                self.emitter
                    .move_element_out(size < 2 && !unsigned, size, rt, dest.host(), lane);
            } else {
                self.emitter.ins_general_sized(size, dest.host(), lane, rt);
            }
            Ok(Flow::Next)
        }
    }

    /// VMRS Rt, FPSCR (Rt = PC: copy FPSCR.NZCV to the guest flags).
    fn vmrs(&mut self, rt: u32) {
        self.emitter.ldr_w_off(SCRATCH_0, host::STATE, offsets::FPSCR);
        if rt == PC {
            self.emitter.and_w_imm(SCRATCH_0, SCRATCH_0, 0xF000_0000, SCRATCH_1);
            self.emitter.msr_nzcv(SCRATCH_0);
            return;
        }
        self.emitter
            .and_w_imm(SCRATCH_0, SCRATCH_0, !FPSCR_CUMULATIVE, SCRATCH_1);
        self.emitter.mrs_fpsr(SCRATCH_1);
        self.emitter
            .and_w_imm(SCRATCH_1, SCRATCH_1, FPSCR_CUMULATIVE, SCRATCH_2);
        self.emitter.orr_w(rt, SCRATCH_0, SCRATCH_1, shift::LSL, 0);
    }

    /// VLDR, VSTR, VLDM, VSTM (VPUSH and VPOP are these) and two-register VMOV.
    fn vfp_load_store(&mut self, word: u32) -> Result<Flow> {
        let bit = |i: u32| (word >> i) & 1 == 1;
        let (before, up, writeback, load, double) = (bit(24), bit(23), bit(21), bit(20), bit(8));
        let rn = (word >> 16) & 0xF;
        let imm8 = word & 0xFF;
        let first = Fp::decode(double, (word >> 12) & 0xF, (word >> 22) & 1);
        if !before && !up {
            return if bit(22) && !writeback {
                self.vfp_move_pair(word)
            } else {
                Err(())
            };
        }
        if before && !writeback {
            // VLDR / VSTR
            let offset = if up { imm8 * 4 } else { (imm8 * 4).wrapping_neg() };
            if rn == PC {
                self.emitter
                    .mov_w_imm(SCRATCH_0, (self.pc_value() & !3).wrapping_add(offset));
            } else {
                self.emitter.add_w_any(SCRATCH_0, rn, offset, SCRATCH_1);
            }
            self.emitter.add_x_uxtw(SCRATCH_1, host::MEMORY, SCRATCH_0);
            if load {
                self.emitter
                    .ld1_lane(double, first.host(), first.lane(), SCRATCH_1, false);
            } else {
                self.emitter
                    .st1_lane(double, first.host(), first.lane(), SCRATCH_1, false);
            }
            return Ok(Flow::Next);
        }
        if before && up {
            return Err(()); // undefined
        }
        // VLDM / VSTM: increment-after, or decrement-before with writeback
        let count = if double { imm8 / 2 } else { imm8 };
        if rn == PC || count == 0 || (double && count > 16) || first.index + count > 32 {
            return Err(());
        }
        let bytes = imm8 * 4;
        if up {
            self.emitter.mov_w(SCRATCH_0, rn);
        } else {
            self.emitter.sub_w_imm(SCRATCH_0, rn, bytes);
        }
        self.emitter.add_x_uxtw(SCRATCH_1, host::MEMORY, SCRATCH_0);
        let mut reg = first;
        for _ in 0..count {
            if load {
                self.emitter.ld1_lane(double, reg.host(), reg.lane(), SCRATCH_1, true);
            } else {
                self.emitter.st1_lane(double, reg.host(), reg.lane(), SCRATCH_1, true);
            }
            reg = reg.next();
        }
        if writeback {
            if up {
                self.emitter.add_w_imm(rn, rn, bytes);
            } else {
                self.emitter.mov_w(rn, SCRATCH_0);
            }
        }
        Ok(Flow::Next)
    }

    /// VMOV between two core registers and two singles or one double.
    fn vfp_move_pair(&mut self, word: u32) -> Result<Flow> {
        let (rt, rt2) = ((word >> 12) & 0xF, (word >> 16) & 0xF);
        let to_core = (word >> 20) & 1 == 1;
        if (word >> 4) & 0b1101 != 0b0001 || rt == PC || rt2 == PC || (to_core && rt == rt2) {
            return Err(());
        }
        let double = (word >> 8) & 1 == 1;
        let source = Fp::decode(double, word & 0xF, (word >> 5) & 1);
        if double {
            if to_core {
                self.emitter.umov(true, SCRATCH_0, source.host(), source.lane());
                self.emitter.mov_w(rt, SCRATCH_0);
                self.emitter.lsr_x_imm(SCRATCH_0, SCRATCH_0, 32);
                self.emitter.mov_w(rt2, SCRATCH_0);
            } else {
                self.emitter.mov_w(SCRATCH_0, rt);
                self.emitter.orr_x(SCRATCH_0, SCRATCH_0, rt2, shift::LSL, 32);
                self.emitter.ins_general(true, source.host(), source.lane(), SCRATCH_0);
            }
        } else {
            if source.index == 31 {
                return Err(());
            }
            for (fp_reg, core) in [(source, rt), (source.next(), rt2)] {
                if to_core {
                    self.emitter.umov(false, core, fp_reg.host(), fp_reg.lane());
                } else {
                    self.emitter.ins_general(false, fp_reg.host(), fp_reg.lane(), core);
                }
            }
        }
        Ok(Flow::Next)
    }
}
