//! Unit tests verifying NEON shift, long-operand, and lane/duplicate load-store translations.
//!
//! Run by `cargo test -p arm32-bridge` against known NDK assembler encodings for both sides.
//! Uses `super::Translator`, `crate::translator::emit::Asm`, and `crate::engine::memory::GuestMem`.
//!
//! Main parts: `shift_and_long_translations` and `lane_and_duplicate_load_store_translations`.

use super::Translator;
use crate::engine::memory::GuestMem;
use crate::translator::emit::Asm;

/// Shifts by immediate and three-different-length forms, translated; both sides
/// checked against the NDK assembler (guest ARMv7, host ARM64).
#[test]
fn shift_and_long_translations() {
    let cases: &[(u32, &[u32])] = &[
        (0xF2A1_2054, &[0x4F21_0441]),                           // vshr.s32 q1, q2, #31
        (0xF2A0_3595, &[0x5E18_0451, 0x5F60_5630, 0x6E18_0601]), // vshl.i64 d3, d5, #32
        (0xF39D_4116, &[0x4EA2_1C50, 0x2F1D_1470, 0x6E08_0602]), // vsra.u16 d4, d6, #3
        (0xF3A0_0452, &[0x6F20_4420]),                           // vsri.32 q0, q1, #32
        (0xF3BF_45D6, &[0x6F7F_5462]),                           // vsli.64 q2, q3, #63
        (0xF38F_1612, &[0x2F0F_6430, 0x6E18_0600]),              // vqshlu.s8 d1, d2, #7
        (0xF385_0791, &[0x5E18_0411, 0x7F45_7630, 0x6E08_0600]), // vqshl.u64 d0, d1, #5
        (0xF280_2292, &[0x5F40_2430, 0x6E08_0601]),              // vrshr.s64 d2, d2, #64
        (0xF388_835A, &[0x6F08_34A4]),                           // vrsra.u8 q4, q5, #8
        (0xF288_1814, &[0x0F08_8450, 0x6E18_0600]),              // vshrn.i16 d1, q2, #8
        (0xF2A0_0852, &[0x0F20_8C30, 0x6E08_0600]),              // vrshrn.i64 d0, q1, #32
        (0xF390_3818, &[0x2F10_8490, 0x6E18_0601]),              // vqshrun.s32 d3, q4, #16
        (0xF38F_2850, &[0x2F0F_8C10, 0x6E08_0601]),              // vqrshrun.s16 d2, q0, #1
        (0xF39D_2910, &[0x2F1D_9410, 0x6E08_0601]),              // vqshrn.u32 d2, q0, #3
        (0xF2AC_595C, &[0x0F2C_9CD0, 0x6E18_0602]),              // vqrshrn.s64 d5, q6, #20
        (0xF2B0_0F52, &[0x4F30_FC20]),                           // vcvt.s32.f32 q0, q1, #16
        (0xF3BF_1E13, &[0x5E18_0431, 0x2F3F_E630, 0x6E18_0600]), // vcvt.f32.u32 d1, d3, #1
        (0xF2E5_0572, &[0x4F25_5528]),                           // vshl.i32 q8, q9, #5
        (0xF384_2805, &[0x5E18_0452, 0x2E32_8041]),              // vmlal.u8 q1, d4, d5
        (0xF282_0404, &[0x0E22_4030, 0x6E08_0600]),              // vaddhn.i16 d0, q1, q2
        (0xF292_0103, &[0x5E18_0432, 0x0E72_1020]),              // vaddw.s16 q0, q1, d3
        (0xF3A0_4201, &[0x5E18_0412, 0x2EB2_2002]),              // vsubl.u32 q2, d0, d1
        (0xF3A4_1406, &[0x2EA3_4050, 0x6E18_0600]),              // vraddhn.i64 d1, q2, q3
        (0xF287_6509, &[0x5E18_0471, 0x5E18_0492, 0x0E32_5223]), // vabal.s8 q3, d7, d9
        (0xF392_8703, &[0x5E18_0432, 0x2E72_7024]),              // vabdl.u16 q4, d2, d3
        (0xF2AA_AA0B, &[0x5E18_04B2, 0x0EB2_A0A5]),              // vmlsl.s32 q5, d10, d11
        (0xF291_C902, &[0x5E18_0411, 0x0E61_9226]),              // vqdmlal.s16 q6, d1, d2
        (0xF2A3_EB04, &[0x5E18_0431, 0x0EA2_B227]),              // vqdmlsl.s32 q7, d3, d4
        (0xF295_0D06, &[0x5E18_0451, 0x0E63_D220]),              // vqdmull.s16 q0, d5, d6
        (0xF281_0E02, &[0x5E18_0411, 0x0E21_E220]),              // vmull.p8 q0, d1, d2
        (0xF2EE_ECAF, &[0x5E18_05F2, 0x0EB2_C1EF]),              // vmull.s32 q15, d30, d31
        (0xF298_360A, &[0x0E65_6090, 0x6E18_0601]),              // vsubhn.i32 d3, q4, q5
        (0xF380_2602, &[0x2E21_6010, 0x6E08_0601]),              // vrsubhn.i16 d2, q0, q1
        (0xF382_2302, &[0x2E21_3021]),                           // vsubw.u8 q1, q1, d2
        (0xF280_0000, &[0x0E20_0000]),                           // vaddl.s8 q0, d0, d0
    ];
    // Undefined encodings stay with the fallback.
    let undefined = [
        0xF2A1_3054,                 // vshr q with an odd Vd
        0xF2A0_0452,                 // vsri with U = 0
        0xF288_1815,                 // vshrn from an odd Vm
        0xF288_1894,                 // vshrn with L = 1
        0xF2B0_0F52 & !(0x20 << 16), // vcvt with imm6 < 32
        0xF384_3805,                 // vmlal into an odd Vd
        0xF283_0404,                 // vaddhn from an odd Vn
        0xF285_0D06,                 // vqdmull.s8
        0xF391_C902,                 // vqdmlal with U = 1
        0xF381_0E02,                 // vmull.p8 with U = 1
        0xF2A1_0E02,                 // vmull.p64 (ARMv8 crypto)
    ];
    let mem = GuestMem::reserve();
    let translate = |word: u32| {
        let mut translator = Translator {
            emitter: Asm::new(),
            mem,
            pc: 0,
            size: 4,
            count: 0,
            in_it: false,
            thumb: false,
            neon_fp: true,
            copy: Vec::new(),
            copy_start: 0,
            read_outside: false,
        };
        translator.neon_data(word).map(|_| translator.emitter.code)
    };
    for &(word, host) in cases {
        assert_eq!(translate(word), Ok(host.to_vec()), "{word:#010x}");
    }
    for word in undefined {
        assert!(translate(word).is_err(), "{word:#010x}");
    }
}

/// Single-lane VLD2-VLD4 / VST2-VST4 and duplicate-to-all-lanes VLD2-VLD4 translations,
/// checked against NDK ARMv7 and ARM64 assembler output.
#[test]
fn lane_and_duplicate_load_store_translations() {
    let cases: &[(u32, &[u32])] = &[
        // vld4.8 {d16[4], d17[4], d18[4], d19[4]}, [r8]
        (
            0xF4E8_038F,
            &[0x8B28_4291, 0x0DDF_1228, 0x4DDF_1228, 0x0DDF_1229, 0x4D40_1229],
        ),
        // vst2.16 {d4[1], d6[1]}, [r4:32]
        (0xF484_457F, &[0x8B24_4291, 0x0D9F_4A22, 0x0D00_4A23]),
        // vld2.32 {d0[1], d2[1]}, [r0:64]!
        (0xF4A0_09DD, &[0x8B20_4291, 0x0DDF_9220, 0x0D40_9221, 0x1100_2000]),
        // vst3.8 {d16[3], d17[3], d18[3]}, [r8]
        (0xF4C8_026F, &[0x8B28_4291, 0x0D9F_0E28, 0x4D9F_0E28, 0x0D00_0E29]),
        // vld4.32 {d0[], d2[], d4[], d6[]}, [r0:128]!
        (
            0xF4A0_0FFD,
            &[
                0x8B20_4291,
                0x0DDF_CA30,
                0x6E08_0600,
                0x0DDF_CA30,
                0x6E08_0601,
                0x0DDF_CA30,
                0x6E08_0602,
                0x0D40_CA30,
                0x6E08_0603,
                0x1100_4000,
            ],
        ),
        // vld3.16 {d0[], d2[], d4[]}, [r0], r1
        (
            0xF4A0_0E61,
            &[
                0x8B20_4291,
                0x0DDF_C630,
                0x6E08_0600,
                0x0DDF_C630,
                0x6E08_0601,
                0x0D40_C630,
                0x6E08_0602,
                0x0B01_0000,
            ],
        ),
    ];
    let undefined = [
        0xF480_0C0F, // duplicate-to-all-lanes with L = 0 (store)
        0xF4A0_0C1F, // vld1.8 {d0[]}, [r0:aligned] (a = 1 undefined for 8-bit VLD1)
        0xF4A0_0E1F, // vld3.8 {d0[], d1[], d2[]}, [r0:aligned] (a = 1 undefined for VLD3)
        0xF4A0_0FEF, // vld4 all-lanes with size = 3, a = 0
        0xF4A0_092F, // vld2.32 single lane with index_align bit 1 = 1
        0xF4A0_0A1F, // vld3.32 single lane with index_align low bits != 0
        0xF4A0_0B3F, // vld4.32 single lane with align = 0b11
        0xF4A0_081F, // vld1.32 single lane with align = 0b01
        0xF4E0_E30F, // vld4.8 starting at d30 (d30..d33 out of range)
        0xF4E0_C72F, // vld4.16 with spacing 2 starting at d28 (d28, d30, d32, d34 out of range)
    ];
    let mem = GuestMem::reserve();
    let translate = |word: u32| {
        let mut translator = Translator {
            emitter: Asm::new(),
            mem,
            pc: 0,
            size: 4,
            count: 0,
            in_it: false,
            thumb: false,
            neon_fp: true,
            copy: Vec::new(),
            copy_start: 0,
            read_outside: false,
        };
        translator.neon_load_store(word).map(|_| translator.emitter.code)
    };
    for &(word, host) in cases {
        assert_eq!(translate(word), Ok(host.to_vec()), "{word:#010x}");
    }
    for word in undefined {
        assert!(translate(word).is_err(), "{word:#010x}");
    }
}
