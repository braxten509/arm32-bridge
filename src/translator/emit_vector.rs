//! ARM64 scalar floating-point and NEON vector encoders on `Asm`.
//!
//! Used by `src/translator/{vfp,neon}.rs` and re-exported through `src/translator/emit.rs`.
//! Uses `emit::{Asm, Reg}` to append encoded 32-bit machine instructions.
//!
//! Main parts, in order: `fp` scalar opcode constants, `simd` vector opcode constants, scalar
//! floating-point encoders, and SIMD lane/vector/structure encoders on `Asm`.

use super::emit::{Asm, Reg};

/// Scalar floating-point opcodes for `fp1`, `fp2` and `fp3` (single; `double` sets the type).
pub mod fp {
    pub const FMUL: u32 = 0x1E20_0800;
    pub const FDIV: u32 = 0x1E20_1800;
    pub const FADD: u32 = 0x1E20_2800;
    pub const FSUB: u32 = 0x1E20_3800;
    pub const FNMUL: u32 = 0x1E20_8800;
    pub const FMADD: u32 = 0x1F00_0000;
    pub const FMSUB: u32 = 0x1F00_8000;
    pub const FNMADD: u32 = 0x1F20_0000;
    pub const FNMSUB: u32 = 0x1F20_8000;
    pub const FABS: u32 = 0x1E20_C000;
    pub const FNEG: u32 = 0x1E21_4000;
    pub const FSQRT: u32 = 0x1E21_C000;
    /// fcvt sd, dn (source type double)
    pub const FCVT_TO_SINGLE: u32 = 0x1E22_4000;
    /// fcvt dd, sn (source type single)
    pub const FCVT_TO_DOUBLE: u32 = 0x1E22_C000;
}

/// Three-register vector opcodes for `simd3` (element size in bits 22-23 for ADD/SUB).
pub mod simd {
    pub const ADD: u32 = 0x0E20_8400;
    pub const SUB: u32 = 0x2E20_8400;
    pub const AND: u32 = 0x0E20_1C00;
    pub const BIC: u32 = 0x0E60_1C00;
    pub const ORR: u32 = 0x0EA0_1C00;
    pub const ORN: u32 = 0x0EE0_1C00;
    pub const EOR: u32 = 0x2E20_1C00;
    pub const FADD: u32 = 0x0E20_D400;
    pub const FSUB: u32 = 0x0EA0_D400;
    pub const FMUL: u32 = 0x2E20_DC00;
    pub const FMAX: u32 = 0x0E20_F400;
    pub const FMIN: u32 = 0x0EA0_F400;
    // Two-register (one source) single-precision vector operations.
    pub const SCVTF: u32 = 0x0E21_D800;
    pub const UCVTF: u32 = 0x2E21_D800;
    pub const FCVTZS: u32 = 0x0EA1_B800;
    pub const FCVTZU: u32 = 0x2EA1_B800;
    // One-source operations that take an element size at bits 22-23.
    pub const REV64: u32 = 0x0E20_0800;
    pub const REV32: u32 = 0x2E20_0800;
    pub const REV16: u32 = 0x0E20_1800;
    pub const NOT: u32 = 0x2E20_5800;
    pub const NEG: u32 = 0x2E20_B800;
    pub const ABS: u32 = 0x0E20_B800;
    pub const FNEG: u32 = 0x2EA0_F800;
    pub const FABS: u32 = 0x0EA0_F800;
    // Permutes (three-register form, element size at bits 22-23).
    pub const TRN1: u32 = 0x0E00_2800;
    pub const TRN2: u32 = 0x0E00_6800;
    pub const ZIP1: u32 = 0x0E00_3800;
    pub const ZIP2: u32 = 0x0E00_7800;
    pub const UZP1: u32 = 0x0E00_1800;
    pub const UZP2: u32 = 0x0E00_5800;
    // Element load/store base encodings.
    pub const LANE_BASE: u32 = 0x0D00_0000;
    pub const LANE_POST_BASE: u32 = 0x0D9F_0000;
    pub const LOAD_REPLICATE_BASE: u32 = 0x0D40_C000;
    pub const LOAD_REPLICATE_POST_BASE: u32 = 0x0DDF_C000;
}

impl Asm {
    // ---- floating point (v registers; `double` picks .d/double or .s/single) ----

    fn element(double: bool, lane: u32) -> u32 {
        if double {
            (lane << 4) | 0b1000
        } else {
            (lane << 3) | 0b100
        }
    }

    fn fp_type(double: bool) -> u32 {
        (double as u32) << 22
    }

    /// dup sd/dd, vn.s/d[lane]: an element to lane 0 of a scalar.
    pub fn dup_element(&mut self, double: bool, rd: Reg, rn: Reg, lane: u32) {
        self.emit(0x5E00_0400 | (Self::element(double, lane) << 16) | (rn << 5) | rd);
    }

    /// ins vd.s/d[lane], vn.s/d[from]
    pub fn ins_element(&mut self, double: bool, rd: Reg, lane: u32, rn: Reg, from: u32) {
        let imm4 = if double { from << 3 } else { from << 2 };
        self.emit(0x6E00_0400 | (Self::element(double, lane) << 16) | (imm4 << 11) | (rn << 5) | rd);
    }

    /// ins vd.s[lane], wn / ins vd.d[lane], xn
    pub fn ins_general(&mut self, double: bool, rd: Reg, lane: u32, rn: Reg) {
        self.emit(0x4E00_1C00 | (Self::element(double, lane) << 16) | (rn << 5) | rd);
    }

    /// umov wd, vn.s[lane] / umov xd, vn.d[lane]
    pub fn umov(&mut self, double: bool, rd: Reg, rn: Reg, lane: u32) {
        self.emit(0x0E00_3C00 | ((double as u32) << 30) | (Self::element(double, lane) << 16) | (rn << 5) | rd);
    }

    /// Two-source scalar operation (`fp::FMUL` and so on).
    pub fn fp2(&mut self, op: u32, double: bool, rd: Reg, rn: Reg, rm: Reg) {
        self.emit(op | Self::fp_type(double) | (rm << 16) | (rn << 5) | rd);
    }

    /// Three-source scalar operation (`fp::FMADD` and so on): rd = ra ± rn*rm.
    pub fn fp3(&mut self, op: u32, double: bool, rd: Reg, rn: Reg, rm: Reg, ra: Reg) {
        self.emit(op | Self::fp_type(double) | (rm << 16) | (ra << 10) | (rn << 5) | rd);
    }

    /// One-source scalar operation (`fp::FABS` and so on); `double` is the source type.
    pub fn fp1(&mut self, op: u32, double: bool, rd: Reg, rn: Reg) {
        self.emit(op | Self::fp_type(double) | (rn << 5) | rd);
    }

    /// fcmp / fcmpe with a register or zero.
    pub fn fcmp(&mut self, double: bool, rn: Reg, rm: Reg, zero: bool, signaling: bool) {
        let opc = ((signaling as u32) << 4) | ((zero as u32) << 3);
        self.emit(0x1E20_2000 | Self::fp_type(double) | (rm << 16) | (rn << 5) | opc);
    }

    /// fmov sd/dd, #imm8 (VFPExpandImm encoding)
    pub fn fmov_imm(&mut self, double: bool, rd: Reg, imm8: u32) {
        self.emit(0x1E20_1000 | Self::fp_type(double) | (imm8 << 13) | rd);
    }

    /// scvtf / ucvtf sd/dd, wn
    pub fn int_to_float(&mut self, signed: bool, double: bool, rd: Reg, rn: Reg) {
        let op = if signed { 0x1E22_0000 } else { 0x1E23_0000 };
        self.emit(op | Self::fp_type(double) | (rn << 5) | rd);
    }

    /// scvtf / ucvtf sd/dd, wn, #fbits (1..=32): wn read as a fixed-point number
    pub fn fixed_to_float(&mut self, signed: bool, double: bool, rd: Reg, rn: Reg, fbits: u32) {
        let op = if signed { 0x1E02_0000 } else { 0x1E03_0000 };
        self.emit(op | Self::fp_type(double) | ((64 - fbits) << 10) | (rn << 5) | rd);
    }

    /// fcvtzs / fcvtzu wd, sn/dn, #fbits (1..=32): to fixed point, toward zero, saturating
    pub fn float_to_fixed(&mut self, signed: bool, double: bool, rd: Reg, rn: Reg, fbits: u32) {
        let op = if signed { 0x1E18_0000 } else { 0x1E19_0000 };
        self.emit(op | Self::fp_type(double) | ((64 - fbits) << 10) | (rn << 5) | rd);
    }

    /// fcvtzs / fcvtzu wd, sn/dn
    pub fn float_to_int(&mut self, signed: bool, double: bool, rd: Reg, rn: Reg) {
        let op = if signed { 0x1E38_0000 } else { 0x1E39_0000 };
        self.emit(op | Self::fp_type(double) | (rn << 5) | rd);
    }

    /// Three-register vector operation (`simd::ADD` and so on); `wide` = 128 bits, `size` = element size code.
    /// 64-bit elements without `wide` (no 1D vector form) use the scalar encoding (ADD, SQADD, USHL, ...).
    pub fn simd3(&mut self, op: u32, wide: bool, size: u32, rd: Reg, rn: Reg, rm: Reg) {
        let form = if !wide && size == 3 {
            0x5000_0000
        } else {
            (wide as u32) << 30
        };
        self.emit(op | form | (size << 22) | (rm << 16) | (rn << 5) | rd);
    }

    /// fmul vd.4s/2s, vn.4s/2s, vm.s[index]
    pub fn fmul_element(&mut self, wide: bool, rd: Reg, rn: Reg, rm: Reg, index: u32) {
        self.emit(
            0x0F80_9000
                | ((wide as u32) << 30)
                | ((index & 1) << 21)
                | ((index >> 1) << 11)
                | (rm << 16)
                | (rn << 5)
                | rd,
        );
    }

    /// mul / mla / mls vd.<T>, vn.<T>, vm.<Ts>[index] (`op` 0x0F00_8000 / 0x2F00_0000 / 0x2F00_4000);
    /// `size` 1 (16-bit lanes, vm below v16) or 2 (32-bit lanes).
    pub fn int_element(&mut self, op: u32, wide: bool, size: u32, rd: Reg, rn: Reg, rm: Reg, index: u32) {
        let (high, low, mid) = if size == 1 {
            (index >> 2, (index >> 1) & 1, index & 1)
        } else {
            (index >> 1, index & 1, 0)
        };
        self.emit(
            op | ((wide as u32) << 30)
                | (size << 22)
                | (low << 21)
                | (mid << 20)
                | (rm << 16)
                | (high << 11)
                | (rn << 5)
                | rd,
        );
    }

    /// mov vd.16b, vn.16b
    pub fn mov_vector(&mut self, rd: Reg, rn: Reg) {
        self.simd3(simd::ORR, true, 0, rd, rn, rn);
    }

    /// ld1 {vt.s/d}[lane], [xn] (with `post`: [xn], #4/#8)
    pub fn ld1_lane(&mut self, double: bool, rt: Reg, lane: u32, rn: Reg, post: bool) {
        self.lane_access(0x0040_0000, double, rt, lane, rn, post);
    }

    /// st1 {vt.s/d}[lane], [xn] (with `post`: [xn], #4/#8)
    pub fn st1_lane(&mut self, double: bool, rt: Reg, lane: u32, rn: Reg, post: bool) {
        self.lane_access(0, double, rt, lane, rn, post);
    }

    fn lane_access(&mut self, load: u32, double: bool, rt: Reg, lane: u32, rn: Reg, post: bool) {
        self.lane_access_sized(load, if double { 3 } else { 2 }, rt, lane, rn, post);
    }

    /// ld1/st1 of one lane of 1 << `size` bytes (with `post`: [xn], #bytes).
    fn lane_access_sized(&mut self, load: u32, size: u32, rt: Reg, lane: u32, rn: Reg, post: bool) {
        let base = if post { simd::LANE_POST_BASE } else { simd::LANE_BASE };
        // Q:S:size hold the lane index above the element size bits.
        let (opcode, index_bits, low) = match size {
            0 => (0b000, lane, 0),
            1 => (0b010, lane << 1, 0),
            2 => (0b100, lane << 2, 0),
            _ => (0b100, lane << 3, 0b01),
        };
        let (wide_bit, high_bit, size_field) = (index_bits >> 3, (index_bits >> 2) & 1, (index_bits & 3) | low);
        self.emit(
            base | load | (wide_bit << 30) | (opcode << 13) | (high_bit << 12) | (size_field << 10) | (rn << 5) | rt,
        );
    }

    /// ld1 / st1 {vt.b/h/s/d}[lane], [xn] (with `post`: [xn], #bytes) for an element of 1 << `size` bytes.
    pub fn lane_load_store(&mut self, load: bool, size: u32, rt: Reg, lane: u32, rn: Reg, post: bool) {
        self.lane_access_sized(if load { 0x0040_0000 } else { 0 }, size, rt, lane, rn, post);
    }

    /// ld1r {vt.8b/4h/2s}, [xn] (with `post`: [xn], #bytes): one element loaded into every lane of the low half.
    pub fn ld1r(&mut self, size: u32, rt: Reg, rn: Reg, post: bool) {
        let base = if post {
            simd::LOAD_REPLICATE_POST_BASE
        } else {
            simd::LOAD_REPLICATE_BASE
        };
        self.emit(base | (size << 10) | (rn << 5) | rt);
    }

    /// Element field (imm5) for an element of 1 << `size` bytes at `lane`.
    fn element_sized(size: u32, lane: u32) -> u32 {
        (lane << (size + 1)) | (1 << size)
    }

    /// ins vd.<size>[lane], wn/xn
    pub fn ins_general_sized(&mut self, size: u32, rd: Reg, lane: u32, rn: Reg) {
        self.emit(0x4E00_1C00 | (Self::element_sized(size, lane) << 16) | (rn << 5) | rd);
    }

    /// umov / smov wd, vn.<size>[lane] (smov only for bytes and halfwords).
    pub fn move_element_out(&mut self, signed: bool, size: u32, rd: Reg, rn: Reg, lane: u32) {
        let op = if signed { 0x0E00_2C00 } else { 0x0E00_3C00 };
        self.emit(op | (Self::element_sized(size, lane) << 16) | (rn << 5) | rd);
    }

    /// sshll / ushll vd.<2x>, vn.<x> (low half), #shift, for elements of 1 << `size` bytes.
    pub fn shift_left_long(&mut self, signed: bool, size: u32, rd: Reg, rn: Reg, shift: u32) {
        let op = if signed { 0x0F00_A400 } else { 0x2F00_A400 };
        self.emit(op | (((8 << size) + shift) << 16) | (rn << 5) | rd);
    }

    /// Shift by immediate (SSHR, SRI, SHRN, SQSHL, ...): `op` holds U and the opcode,
    /// `imm7` is immh:immb. 64-bit elements without `wide` (no 1D vector form) use the scalar encoding.
    pub fn shift_immediate(&mut self, op: u32, wide: bool, imm7: u32, rd: Reg, rn: Reg) {
        let base = if !wide && imm7 >= 64 {
            0x5F00_0400
        } else {
            0x0F00_0400 | ((wide as u32) << 30)
        };
        self.emit(base | op | (imm7 << 16) | (rn << 5) | rd);
    }

    /// One-source vector operation (`simd::SCVTF` and so on).
    pub fn simd2(&mut self, op: u32, wide: bool, rd: Reg, rn: Reg) {
        self.emit(op | ((wide as u32) << 30) | (rn << 5) | rd);
    }

    /// One-source vector operation with an element size (`simd::REV64` and so on).
    pub fn simd2_sized(&mut self, op: u32, wide: bool, size: u32, rd: Reg, rn: Reg) {
        self.emit(op | ((wide as u32) << 30) | (size << 22) | (rn << 5) | rd);
    }

    /// fmov vd.2s/4s, #imm8 (VFPExpandImm) in every lane.
    pub fn fmov_vector_imm(&mut self, wide: bool, rd: Reg, imm8: u32) {
        self.emit(0x0F00_F400 | ((wide as u32) << 30) | ((imm8 >> 5) << 16) | ((imm8 & 0x1F) << 5) | rd);
    }

    /// dup vd.<T>, wn: a core register in every lane (1 << `size` bytes each).
    pub fn dup_general(&mut self, wide: bool, size: u32, rd: Reg, rn: Reg) {
        self.emit(0x0E00_0C00 | ((wide as u32) << 30) | ((1 << size) << 16) | (rn << 5) | rd);
    }

    /// ld2/ld3/ld4 or st2/st3/st4 {vt..vt+count-1}.<T>, [xn] (interleaved structures).
    pub fn structures(&mut self, load: bool, count: u32, wide: bool, size: u32, rt: Reg, rn: Reg) {
        let opcode = match count {
            2 => 0b1000,
            3 => 0b0100,
            _ => 0b0000,
        };
        self.emit(
            0x0C00_0000
                | ((wide as u32) << 30)
                | ((load as u32) << 22)
                | (opcode << 12)
                | (size << 10)
                | (rn << 5)
                | rt,
        );
    }

    /// tbl / tbx vd.8b, {vn.16b - vn+count-1.16b}, vm.8b
    pub fn table_lookup(&mut self, extend: bool, rd: Reg, rn: Reg, count: u32, rm: Reg) {
        self.emit(0x0E00_0000 | (rm << 16) | ((count - 1) << 13) | ((extend as u32) << 12) | (rn << 5) | rd);
    }

    /// movi vd.8b/16b, #imm8
    pub fn movi_bytes(&mut self, wide: bool, rd: Reg, imm8: u32) {
        self.emit(0x0F00_E400 | ((wide as u32) << 30) | (((imm8 >> 5) & 7) << 16) | ((imm8 & 0x1F) << 5) | rd);
    }

    /// ext vd, vn, vm, #bytes: bytes from the pair vm:vn starting at `bytes`.
    pub fn ext(&mut self, wide: bool, rd: Reg, rn: Reg, rm: Reg, bytes: u32) {
        self.emit(0x2E00_0000 | ((wide as u32) << 30) | (rm << 16) | (bytes << 11) | (rn << 5) | rd);
    }

    /// dup vd.<T>, vn.<size>[lane]
    pub fn dup_lanes(&mut self, wide: bool, size: u32, rd: Reg, rn: Reg, lane: u32) {
        self.emit(0x0E00_0400 | ((wide as u32) << 30) | (Self::element_sized(size, lane) << 16) | (rn << 5) | rd);
    }
}
