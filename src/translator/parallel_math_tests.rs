//! Differential tests verifying ARM and Thumb-2 parallel and saturating JIT ops against Unicorn.
//!
//! Included as a `#[cfg(test)]` submodule of `super` (`crate::translator::thumb`). Uses
//! `unicorn_engine` (`Arch::ARM`) as the ground-truth ARMv7 reference and `super::arm64_test_runner`
//! to execute emitted ARM64 machine code and check `r0..r12`, `APSR.Q`, `APSR.GE[3:0]`, and
//! untouched `NZCV` bit-for-bit.
//!
//! Main parts, in order: Unicorn differential helpers, sample edge-case inputs, and tests covering
//! all 36 parallel ops, `SEL`, `QADD`/`QSUB`/`QDADD`/`QDSUB`, `USAD8`/`USADA8`,
//! `SMLAD`/`SMLSD`/`SMUAD`/`SMUSD`, and Thumb-2 `SP` rejection.

use unicorn_engine::unicorn_const::{Arch, Mode, Prot};
use unicorn_engine::{RegisterARM, Unicorn};

use super::arm64_test_runner::{run_arm64, MachineInput, MachineOutput};
use super::Translator;
use crate::engine::memory::GuestMem;
use crate::translator::emit::Asm;

const CODE_ADDRESS: u64 = 0x1000;
const CPSR_NZCV_MASK: u32 = 0xF000_0000;
const CPSR_SATURATION_GE_MASK: u32 = (1 << 27) | (0xF << 16);

fn make_translator(thumb: bool) -> Translator {
    Translator {
        emitter: Asm::new(),
        mem: GuestMem::reserve(),
        pc: CODE_ADDRESS as u32,
        size: 4,
        count: 0,
        in_it: false,
        thumb,
        neon_fp: false,
        copy: Vec::new(),
        copy_start: 0,
        read_outside: false,
    }
}

fn translate_single_arm(word: u32) -> Vec<u32> {
    let mut translator = make_translator(false);
    translator
        .arm_body(word)
        .unwrap_or_else(|_| panic!("ARM instruction {word:#010x} was not translated"));
    translator.emitter.finish();
    translator.emitter.code
}

fn translate_single_thumb32(first_half: u32, second_half: u32) -> Vec<u32> {
    let mut translator = make_translator(true);
    translator
        .thumb32(first_half, second_half)
        .unwrap_or_else(|_| panic!("Thumb-2 instruction {first_half:#06x}_{second_half:#06x} was not translated"));
    translator.emitter.finish();
    translator.emitter.code
}

fn run_unicorn(bytes: &[u8], thumb: bool, input: MachineInput, target_register: RegisterARM) -> MachineOutput {
    let mode = if thumb { Mode::THUMB } else { Mode::ARM } | Mode::LITTLE_ENDIAN;
    let mut uc = Unicorn::new(Arch::ARM, mode).expect("create ARM Unicorn");
    uc.mem_map(CODE_ADDRESS, 0x1000, Prot::ALL).expect("map code");
    uc.mem_write(CODE_ADDRESS, bytes).expect("write instruction");

    let initial_cpsr = 0x10 | 0xA000_0000 | (input.cpsr_other & CPSR_SATURATION_GE_MASK);
    uc.reg_write(RegisterARM::CPSR, u64::from(initial_cpsr)).unwrap();
    uc.reg_write(RegisterARM::R0, u64::from(input.r0)).unwrap();
    uc.reg_write(RegisterARM::R1, u64::from(input.r1)).unwrap();
    uc.reg_write(RegisterARM::R2, u64::from(input.r2)).unwrap();
    uc.reg_write(RegisterARM::R3, u64::from(input.r3)).unwrap();

    let start = CODE_ADDRESS | u64::from(thumb);
    uc.emu_start(start, CODE_ADDRESS + bytes.len() as u64, 0, 1)
        .expect("execute instruction in Unicorn");

    let end_cpsr = uc.reg_read(RegisterARM::CPSR).unwrap() as u32;
    assert_eq!(
        end_cpsr & CPSR_NZCV_MASK,
        initial_cpsr & CPSR_NZCV_MASK,
        "reference instruction unexpectedly changed NZCV"
    );
    MachineOutput {
        result: uc.reg_read(target_register).unwrap() as u32,
        cpsr_other: end_cpsr & CPSR_SATURATION_GE_MASK,
    }
}

fn check_arm(label: &str, word: u32, inputs: &[MachineInput], target_index: usize) {
    let translated = translate_single_arm(word);
    let target_reg = [RegisterARM::R0, RegisterARM::R1, RegisterARM::R2, RegisterARM::R3][target_index];
    for &input in inputs {
        let expected = run_unicorn(&word.to_le_bytes(), false, input, target_reg);
        let actual = run_arm64(&translated, input, target_index);
        assert_eq!(
            actual, expected,
            "ARM {label} ({word:#010x}) mismatch for r1={:#010x} r2={:#010x} r3={:#010x} cpsr_other={:#010x}",
            input.r1, input.r2, input.r3, input.cpsr_other
        );
    }
}

fn check_thumb32(label: &str, first_half: u32, second_half: u32, inputs: &[MachineInput], target_index: usize) {
    let translated = translate_single_thumb32(first_half, second_half);
    let mut bytes = [0u8; 4];
    bytes[..2].copy_from_slice(&(first_half as u16).to_le_bytes());
    bytes[2..].copy_from_slice(&(second_half as u16).to_le_bytes());
    let target_reg = [RegisterARM::R0, RegisterARM::R1, RegisterARM::R2, RegisterARM::R3][target_index];
    for &input in inputs {
        let expected = run_unicorn(&bytes, true, input, target_reg);
        let actual = run_arm64(&translated, input, target_index);
        assert_eq!(
            actual, expected,
            "Thumb-2 {label} ({first_half:#06x}_{second_half:#06x}) mismatch for r1={:#010x} r2={:#010x} r3={:#010x} cpsr_other={:#010x}",
            input.r1, input.r2, input.r3, input.cpsr_other
        );
    }
}

fn sample_inputs() -> Vec<MachineInput> {
    vec![
        MachineInput {
            r0: 0x1122_3344,
            r1: 0x0001_0002,
            r2: 0x0003_0004,
            r3: 0x0000_0005,
            cpsr_other: 0,
        },
        MachineInput {
            r0: 0,
            r1: 0x7FFF_8000,
            r2: 0x7FFF_8000,
            r3: 0x7FFF_FFFF,
            cpsr_other: 0x080A_0000,
        },
        MachineInput {
            r0: 0,
            r1: 0x8000_8000,
            r2: 0x8000_8000,
            r3: 0x8000_0000,
            cpsr_other: 0x0005_0000,
        },
        MachineInput {
            r0: 0,
            r1: 0xFF80_7F00,
            r2: 0x0180_81FF,
            r3: 0x4000_0000,
            cpsr_other: 0x000F_0000,
        },
        MachineInput {
            r0: 0,
            r1: 0x00FF_00FF,
            r2: 0x0101_FF00,
            r3: 0xC000_0000,
            cpsr_other: 0x0803_0000,
        },
        MachineInput {
            r0: 0,
            r1: 0x4000_0000,
            r2: 0x4000_0000,
            r3: 0xFFFF_FFFF,
            cpsr_other: 0,
        },
        MachineInput {
            r0: 0,
            r1: 0x8000_0001,
            r2: 0xC000_0000,
            r3: 0x0000_0000,
            cpsr_other: 0,
        },
        MachineInput {
            r0: 0,
            r1: 0xDEAD_BEEF,
            r2: 0xCAFE_BABE,
            r3: 0x1234_5678,
            cpsr_other: 0x0009_0000,
        },
    ]
}

#[test]
fn all_36_parallel_ops_match_unicorn_in_arm_and_thumb2() {
    let inputs = sample_inputs();
    let arm_prefixes = [
        ("S", 0b001u32),
        ("Q", 0b010),
        ("SH", 0b011),
        ("U", 0b101),
        ("UQ", 0b110),
        ("UH", 0b111),
    ];
    let arm_shapes = [
        ("ADD16", 0b000u32),
        ("ASX", 0b001),
        ("SAX", 0b010),
        ("SUB16", 0b011),
        ("ADD8", 0b100),
        ("SUB8", 0b111),
    ];
    for &(prefix_name, op1) in &arm_prefixes {
        for &(shape_name, op2) in &arm_shapes {
            let name = format!("{prefix_name}{shape_name}");
            let word = 0xE600_0F10 | (op1 << 20) | (1 << 16) | (op2 << 5) | 2;
            check_arm(&name, word, &inputs, 0);
            let aliased = 0xE600_0F10 | (op1 << 20) | (1 << 16) | (1 << 12) | (op2 << 5) | 2;
            check_arm(&format!("{name}_alias"), aliased, &inputs, 1);
        }
    }

    let thumb_shapes = [
        ("ADD8", 0b1000u32),
        ("ADD16", 0b1001),
        ("ASX", 0b1010),
        ("SUB8", 0b1100),
        ("SUB16", 0b1101),
        ("SAX", 0b1110),
    ];
    let thumb_prefixes = [
        ("S", 0b000u32),
        ("Q", 0b001),
        ("SH", 0b010),
        ("U", 0b100),
        ("UQ", 0b101),
        ("UH", 0b110),
    ];
    for &(prefix_name, op2) in &thumb_prefixes {
        for &(shape_name, op1) in &thumb_shapes {
            let name = format!("{prefix_name}{shape_name}");
            let first = 0xFA00 | (op1 << 4) | 1;
            let second = 0xF000 | (op2 << 4) | 2;
            check_thumb32(&name, first, second, &inputs, 0);
        }
    }
}

#[test]
fn sel_scalar_saturating_usad8_and_dual_multiply_match_unicorn() {
    let inputs = sample_inputs();

    // SEL r0, r1, r2
    check_arm("SEL", 0xE681_0FB2, &inputs, 0);
    check_thumb32("SEL", 0xFAA1, 0xF082, &inputs, 0);

    // QADD / QSUB / QDADD / QDSUB (ARM bit21=sub, bit22=double; Thumb-2 bit5=sub, bit4=double).
    for (name, arm_op, thumb_op) in [("QADD", 0u32, 0u32), ("QSUB", 1, 2), ("QDADD", 2, 1), ("QDSUB", 3, 3)] {
        let arm_word = 0xE100_0050 | (arm_op << 21) | (1 << 16) | 2;
        check_arm(name, arm_word, &inputs, 0);
        let thumb_first = 0xFA81;
        let thumb_second = 0xF082 | (thumb_op << 4);
        check_thumb32(name, thumb_first, thumb_second, &inputs, 0);
    }

    // USAD8 r0, r1, r2 and USADA8 r0, r1, r2, r3
    check_arm("USAD8", 0xE780_F211, &inputs, 0);
    check_arm("USADA8", 0xE780_3211, &inputs, 0);
    check_thumb32("USAD8", 0xFB71, 0xF002, &inputs, 0);
    check_thumb32("USADA8", 0xFB71, 0x3002, &inputs, 0);

    // SMUAD{X}, SMUSD{X}, SMLAD{X}, SMLSD{X}
    let dual_cases = [
        ("SMUAD", 0b00u32, 15u32, 0b010u32, 0u32),
        ("SMUADX", 0b01, 15, 0b010, 1),
        ("SMUSD", 0b10, 15, 0b100, 0),
        ("SMUSDX", 0b11, 15, 0b100, 1),
        ("SMLAD", 0b00, 3, 0b010, 0),
        ("SMLADX", 0b01, 3, 0b010, 1),
        ("SMLSD", 0b10, 3, 0b100, 0),
        ("SMLSDX", 0b11, 3, 0b100, 1),
    ];
    for (name, arm_op2, ra, thumb_op1, thumb_op2) in dual_cases {
        let arm_word = 0xE700_0010 | (ra << 12) | (2 << 8) | (arm_op2 << 5) | 1;
        let thumb_first = 0xFB00 | (thumb_op1 << 4) | 1;
        let thumb_second = (ra << 12) | (thumb_op2 << 4) | 2;
        // QEMU 5.0 (Unicorn 2.1.5) checks 32-bit overflow before adding `Ra` in SMLAD{X}, which
        // falsely sets Q when `product1 + product2 == +2^31` cancels with negative `Ra`. Filter
        // that one Unicorn quirk here and assert the exact ARMv7 ARM A8.8.173 rule below.
        let unicorn_inputs: Vec<MachineInput> = inputs
            .iter()
            .copied()
            .filter(|input| {
                !(ra != 15
                    && (arm_op2 & 2) == 0
                    && input.r1 == 0x8000_8000
                    && input.r2 == 0x8000_8000
                    && (input.r3 as i32) < 0)
            })
            .collect();
        check_arm(name, arm_word, &unicorn_inputs, 0);
        check_thumb32(name, thumb_first, thumb_second, &unicorn_inputs, 0);
    }

    // ARMv7 ARM A8.8.173: SMLAD checks overflow on the exact 3-term sum `product1 + product2 + Ra`,
    // so `(-32768*-32768) + (-32768*-32768) + (-2^31) == 0` must NOT set APSR.Q.
    let cancel_input = MachineInput {
        r0: 0,
        r1: 0x8000_8000,
        r2: 0x8000_8000,
        r3: 0x8000_0000,
        cpsr_other: 0x0005_0000,
    };
    let arm_smlad = translate_single_arm(0xE700_3211);
    assert_eq!(
        run_arm64(&arm_smlad, cancel_input, 0),
        MachineOutput {
            result: 0,
            cpsr_other: 0x0005_0000,
        }
    );
    let thumb_smlad = translate_single_thumb32(0xFB21, 0x3002);
    assert_eq!(
        run_arm64(&thumb_smlad, cancel_input, 0),
        MachineOutput {
            result: 0,
            cpsr_other: 0x0005_0000,
        }
    );

    // Thumb-2 marks SP (R13) unpredictable in these encodings; decoder must reject it.
    let reject_thumb32 = [
        (0xFA9D, 0xF002), // SADD16 r0, sp, r2
        (0xFA91, 0xFD02), // SADD16 sp, r1, r2
        (0xFA81, 0xF08D), // QADD r0, sp, r1
        (0xFAA1, 0xFD82), // SEL sp, r1, r2
        (0xFB21, 0xD002), // SMLAD r0, r1, r2, sp
        (0xFB71, 0xD002), // USADA8 r0, r1, r2, sp
    ];
    for (first, second) in reject_thumb32 {
        assert!(
            make_translator(true).thumb32(first, second).is_err(),
            "Thumb-2 SP encoding {first:#06x}_{second:#06x} should be rejected"
        );
    }
}
