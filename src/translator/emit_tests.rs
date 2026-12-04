//! Unit tests checking emitted ARM64 integer, floating-point, and vector encodings.
//!
//! Run by `cargo test -p arm32-bridge` to verify machine words produced by `emit::Asm`.
//! Uses `super::emit::{cond, fp, shift, simd, Asm}` and compares words against assembler output.
//!
//! Main parts, in order: integer/flag encodings, scalar float encodings, and vector encodings.

use super::emit::{cond, fp, shift, simd, Asm};

/// Encodings checked against llvm-mc output.
#[test]
fn known_encodings() {
    let mut emitter = Asm::new();
    emitter.add_w(0, 1, 2, shift::LSL, 0); // add w0, w1, w2
    emitter.subs_w_imm(3, 4, 5); // subs w3, w4, #5
    emitter.ldr_w_uxtw(1, 20, 16); // ldr w1, [x20, w16, uxtw]
    emitter.lsl_w_imm(0, 1, 3); // lsl w0, w1, #3
    emitter.lsr_w_imm(0, 1, 3); // lsr w0, w1, #3
    emitter.mrs_nzcv(16); // mrs x16, nzcv
    emitter.cset_w(0, cond::EQ); // cset w0, eq
    emitter.ror_w_imm(2, 3, 8); // ror w2, w3, #8
    emitter.mov_w_imm(5, 0x1234_5678); // movz w5, #0x5678 ; movk w5, #0x1234, lsl #16
    emitter.and_w_imm(0, 1, 0xFF, 16); // and w0, w1, #0xff
    emitter.and_w_imm(2, 3, 0x3000_0000, 16); // and w2, w3, #0x30000000
    emitter.orr_w_imm(4, 5, 0x0F0F_0F0F, 16); // orr w4, w5, #0x0f0f0f0f
    emitter.eor_w_imm(6, 7, 0x8000_0000, 16); // eor w6, w7, #0x80000000
    emitter.add_x_uxtw(17, 20, 16); // add x17, x20, w16, uxtw
    assert_eq!(
        emitter.code,
        vec![
            0x0B02_0020,
            0x7100_1483,
            0xB870_4A81,
            0x531D_7020,
            0x5303_7C20,
            0xD53B_4210,
            0x1A9F_17E0,
            0x1383_2062,
            0x528A_CF05,
            0x72A2_4685,
            0x1200_1C20,
            0x1204_0462,
            0x3200_CCA4,
            0x5201_00E6,
            0x8B30_4291,
        ]
    );
}

/// Float encodings checked against the NDK assembler.
#[test]
fn float_encodings() {
    let mut emitter = Asm::new();
    emitter.mrs_fpcr(16);
    emitter.msr_fpcr(16);
    emitter.mrs_fpsr(17);
    emitter.msr_fpsr(17);
    emitter.dup_element(false, 16, 3, 2); // mov s16, v3.s[2]
    emitter.dup_element(true, 16, 3, 1); // mov d16, v3.d[1]
    emitter.ins_element(false, 5, 3, 16, 0); // mov v5.s[3], v16.s[0]
    emitter.ins_element(true, 5, 1, 17, 1); // mov v5.d[1], v17.d[1]
    emitter.ins_general(false, 5, 1, 7); // mov v5.s[1], w7
    emitter.ins_general(true, 5, 1, 16); // mov v5.d[1], x16
    emitter.umov(false, 3, 5, 3); // mov w3, v5.s[3]
    emitter.umov(true, 16, 5, 1); // mov x16, v5.d[1]
    emitter.fp2(fp::FMUL, false, 16, 1, 17);
    emitter.fp2(fp::FDIV, true, 16, 1, 17);
    emitter.fp2(fp::FADD, false, 16, 1, 17);
    emitter.fp2(fp::FSUB, true, 16, 1, 17);
    emitter.fp2(fp::FNMUL, false, 16, 1, 17);
    emitter.fp3(fp::FMADD, false, 16, 1, 17, 18);
    emitter.fp3(fp::FMSUB, true, 16, 1, 17, 18);
    emitter.fp3(fp::FNMADD, false, 16, 1, 17, 18);
    emitter.fp3(fp::FNMSUB, true, 16, 1, 17, 18);
    emitter.fp1(fp::FABS, false, 16, 17);
    emitter.fp1(fp::FNEG, true, 16, 17);
    emitter.fp1(fp::FSQRT, false, 16, 17);
    emitter.fp1(fp::FCVT_TO_SINGLE, true, 16, 17); // fcvt s16, d17
    emitter.fp1(fp::FCVT_TO_DOUBLE, false, 16, 17); // fcvt d16, s17
    emitter.fcmp(false, 16, 17, false, false);
    emitter.fcmp(true, 16, 0, true, false);
    emitter.fcmp(false, 16, 17, false, true);
    emitter.fcmp(true, 16, 0, true, true);
    emitter.fmov_imm(false, 16, 0x70); // fmov s16, #1.0
    emitter.fmov_imm(true, 16, 0xE0); // fmov d16, #-0.5
    emitter.int_to_float(true, false, 16, 16); // scvtf s16, w16
    emitter.int_to_float(false, true, 16, 16); // ucvtf d16, w16
    emitter.float_to_int(true, false, 16, 17); // fcvtzs w16, s17
    emitter.float_to_int(false, true, 16, 17); // fcvtzu w16, d17
    emitter.ld1_lane(false, 3, 3, 17, false); // ld1 {v3.s}[3], [x17]
    emitter.ld1_lane(true, 3, 1, 17, true); // ld1 {v3.d}[1], [x17], #8
    emitter.st1_lane(false, 3, 2, 17, true); // st1 {v3.s}[2], [x17], #4
    emitter.st1_lane(true, 3, 0, 17, false); // st1 {v3.d}[0], [x17]
    assert_eq!(
        emitter.code,
        vec![
            0xD53B_4410,
            0xD51B_4410,
            0xD53B_4431,
            0xD51B_4431,
            0x5E14_0470,
            0x5E18_0470,
            0x6E1C_0605,
            0x6E18_4625,
            0x4E0C_1CE5,
            0x4E18_1E05,
            0x0E1C_3CA3,
            0x4E18_3CB0,
            0x1E31_0830,
            0x1E71_1830,
            0x1E31_2830,
            0x1E71_3830,
            0x1E31_8830,
            0x1F11_4830,
            0x1F51_C830,
            0x1F31_4830,
            0x1F71_C830,
            0x1E20_C230,
            0x1E61_4230,
            0x1E21_C230,
            0x1E62_4230,
            0x1E22_C230,
            0x1E31_2200,
            0x1E60_2208,
            0x1E31_2210,
            0x1E60_2218,
            0x1E2E_1010,
            0x1E7C_1010,
            0x1E22_0210,
            0x1E63_0210,
            0x1E38_0230,
            0x1E79_0230,
            0x4D40_9223,
            0x4DDF_8623,
            0x4D9F_8223,
            0x0D00_8623,
        ]
    );
}

/// Vector encodings checked against the NDK assembler.
#[test]
fn vector_encodings() {
    let mut emitter = Asm::new();
    emitter.simd3(simd::ADD, true, 2, 16, 1, 17); // add v16.4s
    emitter.simd3(simd::SUB, false, 0, 16, 1, 17); // sub v16.8b
    emitter.simd3(simd::ADD, true, 3, 16, 1, 17); // add v16.2d
    emitter.simd3(simd::AND, true, 0, 16, 1, 17);
    emitter.simd3(simd::BIC, false, 0, 16, 1, 17);
    emitter.simd3(simd::ORR, true, 0, 16, 1, 17);
    emitter.simd3(simd::ORN, false, 0, 16, 1, 17);
    emitter.simd3(simd::EOR, true, 0, 16, 1, 17);
    emitter.simd3(simd::FADD, true, 0, 16, 1, 17);
    emitter.simd3(simd::FSUB, false, 0, 16, 1, 17);
    emitter.simd3(simd::FMUL, true, 0, 16, 1, 17);
    emitter.fmul_element(true, 16, 1, 7, 3);
    emitter.fmul_element(false, 16, 1, 7, 1);
    emitter.fmul_element(true, 16, 1, 7, 2);
    assert_eq!(
        emitter.code,
        vec![
            0x4EB1_8430,
            0x2E31_8430,
            0x4EF1_8430,
            0x4E31_1C30,
            0x0E71_1C30,
            0x4EB1_1C30,
            0x0EF1_1C30,
            0x6E31_1C30,
            0x4E31_D430,
            0x0EB1_D430,
            0x6E31_DC30,
            0x4FA7_9830,
            0x0FA7_9030,
            0x4F87_9830,
        ]
    );
}
