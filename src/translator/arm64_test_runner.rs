//! Minimal ARM64 integer block executor for host-side translator differential unit tests.
//!
//! Included as a `#[cfg(test)]` submodule of `super` (`crate::translator::thumb`) and used by
//! `super::parallel_math_tests`. Uses `super::{host, offsets}` to validate `CpuState` accesses.
//!
//! Executes emitted ARM64 integer sequences on x86_64 hosts without requiring an ARM64 CPU,
//! panicking on any flag-setting instruction (`ADDS`/`SUBS`/`ANDS`) or invalid `N`-bit encoding
//! so tests prove host `NZCV`, `FPSR`, and ARM64 encodings stay valid.
//!
//! Main parts, in order: `MachineInput`/`MachineOutput` types, `run_arm64` interpreter loop,
//! and shift, bitmask, and sign-extension helpers.

use super::{host, offsets};

#[derive(Clone, Copy)]
pub(super) struct MachineInput {
    pub(super) r0: u32,
    pub(super) r1: u32,
    pub(super) r2: u32,
    pub(super) r3: u32,
    pub(super) cpsr_other: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MachineOutput {
    pub(super) result: u32,
    pub(super) cpsr_other: u32,
}

/// Executes an emitted ARM64 integer sequence and returns `(target_register, cpsr_other)`.
///
/// Panics on any flag-setting instruction, invalid ARM64 bitfield/logical `N` bit, or unexpected
/// opcode, proving host `NZCV` and `FPSR` remain untouched.
pub(super) fn run_arm64(code: &[u32], input: MachineInput, target_register: usize) -> MachineOutput {
    let mut regs = [0u64; 32];
    regs[0] = u64::from(input.r0);
    regs[1] = u64::from(input.r1);
    regs[2] = u64::from(input.r2);
    regs[3] = u64::from(input.r3);
    regs[host::STATE as usize] = 0x10000;
    let mut cpsr_other = input.cpsr_other;

    let mut pc = 0usize;
    let mut steps = 0usize;
    while pc < code.len() {
        steps += 1;
        assert!(steps < 512, "ARM64 interpreter exceeded step bound at pc={pc}");
        let word = code[pc];
        let mut next_pc = pc + 1;

        let write_w = |regs: &mut [u64; 32], reg: usize, value: u32| {
            if reg != 31 {
                regs[reg] = u64::from(value);
            }
        };
        let write_x = |regs: &mut [u64; 32], reg: usize, value: u64| {
            if reg != 31 {
                regs[reg] = value;
            }
        };
        let read_x = |regs: &[u64; 32], reg: usize| if reg == 31 { 0 } else { regs[reg] };
        let read_w = |regs: &[u64; 32], reg: usize| read_x(regs, reg) as u32;

        if (word & 0x1F80_0000) == 0x1280_0000 {
            // MOVZ / MOVN / MOVK (32-bit)
            let opcode = (word >> 29) & 3;
            let shift = ((word >> 21) & 3) * 16;
            let imm16 = (word >> 5) & 0xFFFF;
            let rd = (word & 0x1F) as usize;
            let value = match opcode {
                0 => !(imm16 << shift),
                2 => imm16 << shift,
                3 => (read_w(&regs, rd) & !(0xFFFF << shift)) | (imm16 << shift),
                _ => panic!("unexpected move wide {word:#010x}"),
            };
            write_w(&mut regs, rd, value);
        } else if (word & 0x7F00_0000) == 0x3400_0000 {
            // CBZ / CBNZ (32-bit and 64-bit)
            let is_64 = (word >> 31) & 1 == 1;
            let non_zero = (word >> 24) & 1 == 1;
            let rt = (word & 0x1F) as usize;
            let imm19 = sign_extend_bits((word >> 5) & 0x7FFFF, 19);
            let value = if is_64 {
                read_x(&regs, rt)
            } else {
                u64::from(read_w(&regs, rt))
            };
            if (value != 0) == non_zero {
                next_pc = (pc as isize + imm19 as isize) as usize;
            }
        } else if (word & 0x7E00_0000) == 0x3600_0000 {
            // TBZ / TBNZ
            let bit = (((word >> 31) & 1) << 5) | ((word >> 19) & 0x1F);
            let non_zero = (word >> 24) & 1 == 1;
            let rt = (word & 0x1F) as usize;
            let imm14 = sign_extend_bits((word >> 5) & 0x3FFF, 14);
            let tested = (read_x(&regs, rt) >> bit) & 1 != 0;
            if tested == non_zero {
                next_pc = (pc as isize + imm14 as isize) as usize;
            }
        } else if (word & 0x1F20_0000) == 0x0B00_0000 {
            // ADD / SUB (shifted register, non-flag-setting, 32-bit and 64-bit)
            let is_64 = (word >> 31) & 1 == 1;
            let subtract = (word >> 30) & 1 == 1;
            let set_flags = (word >> 29) & 1 == 1;
            assert!(!set_flags, "unexpected flag-setting add/sub {word:#010x}");
            let shift_kind = (word >> 22) & 3;
            let rm = ((word >> 16) & 0x1F) as usize;
            let amount = (word >> 10) & 0x3F;
            let rn = ((word >> 5) & 0x1F) as usize;
            let rd = (word & 0x1F) as usize;
            if is_64 {
                let left = read_x(&regs, rn);
                let right = shift_u64(read_x(&regs, rm), shift_kind, amount);
                let result = if subtract {
                    left.wrapping_sub(right)
                } else {
                    left.wrapping_add(right)
                };
                write_x(&mut regs, rd, result);
            } else {
                let left = read_w(&regs, rn);
                let right = shift_u32(read_w(&regs, rm), shift_kind, amount);
                let result = if subtract {
                    left.wrapping_sub(right)
                } else {
                    left.wrapping_add(right)
                };
                write_w(&mut regs, rd, result);
            }
        } else if (word & 0x1F00_0000) == 0x0A00_0000 {
            // AND / BIC / ORR / ORN / EOR / EON (shifted register, 32-bit and 64-bit)
            let is_64 = (word >> 31) & 1 == 1;
            let op = (word >> 29) & 3;
            assert!(op != 3, "unexpected flag-setting ANDS {word:#010x}");
            let shift_kind = (word >> 22) & 3;
            let invert = (word >> 21) & 1 == 1;
            let rm = ((word >> 16) & 0x1F) as usize;
            let amount = (word >> 10) & 0x3F;
            let rn = ((word >> 5) & 0x1F) as usize;
            let rd = (word & 0x1F) as usize;
            if is_64 {
                let left = read_x(&regs, rn);
                let mut right = shift_u64(read_x(&regs, rm), shift_kind, amount);
                if invert {
                    right = !right;
                }
                write_x(&mut regs, rd, apply_logical(op, left, right));
            } else {
                let left = read_w(&regs, rn);
                let mut right = shift_u32(read_w(&regs, rm), shift_kind, amount);
                if invert {
                    right = !right;
                }
                write_w(
                    &mut regs,
                    rd,
                    apply_logical(op, u64::from(left), u64::from(right)) as u32,
                );
            }
        } else if (word & 0x1F80_0000) == 0x1200_0000 {
            // AND / ORR / EOR immediate (32-bit; sf=0 requires N=0 at bit 22).
            let op = (word >> 29) & 3;
            assert!(op != 3, "unexpected flag-setting ANDS imm {word:#010x}");
            assert_eq!(
                (word >> 31) & 1,
                0,
                "unexpected 64-bit logical imm in 32-bit path {word:#010x}"
            );
            assert_eq!((word >> 22) & 1, 0, "invalid N=1 in 32-bit logical imm {word:#010x}");
            let immr = (word >> 16) & 0x3F;
            let imms = (word >> 10) & 0x3F;
            let rn = ((word >> 5) & 0x1F) as usize;
            let rd = (word & 0x1F) as usize;
            let mask = decode_logical_imm32(immr, imms);
            let left = read_w(&regs, rn);
            write_w(
                &mut regs,
                rd,
                apply_logical(op, u64::from(left), u64::from(mask)) as u32,
            );
        } else if (word & 0x1F80_0000) == 0x1300_0000 {
            // SBFM / BFM / UBFM (32-bit and 64-bit; ARM64 requires N == sf at bit 22).
            let is_64 = (word >> 31) & 1 == 1;
            assert_eq!(
                (word >> 22) & 1,
                u32::from(is_64),
                "invalid bitfield N != sf in {word:#010x}"
            );
            let op = (word >> 29) & 3;
            let immr = (word >> 16) & 0x3F;
            let imms = (word >> 10) & 0x3F;
            let rn = ((word >> 5) & 0x1F) as usize;
            let rd = (word & 0x1F) as usize;
            if is_64 {
                let source = read_x(&regs, rn);
                let result = match op {
                    0 => {
                        let width = imms + 1 - immr;
                        let extracted = (source >> immr) & mask64(width);
                        sign_extend_u64(extracted, width)
                    }
                    2 => {
                        if imms >= immr {
                            (source >> immr) & mask64(imms - immr + 1)
                        } else {
                            let shift = 64 - immr;
                            (source & mask64(imms + 1)) << shift
                        }
                    }
                    _ => panic!("unexpected 64-bit bitfield op {word:#010x}"),
                };
                write_x(&mut regs, rd, result);
            } else {
                let source = read_w(&regs, rn);
                let result = match op {
                    0 => {
                        let width = imms + 1 - immr;
                        let extracted = (source >> immr) & mask32(width);
                        sign_extend_bits(extracted, width) as u32
                    }
                    1 => {
                        let destination = read_w(&regs, rd);
                        if imms >= immr {
                            let width = imms - immr + 1;
                            let field = (source >> immr) & mask32(width);
                            (destination & !mask32(width)) | field
                        } else {
                            let lsb = (32 - immr) & 31;
                            let width = imms + 1;
                            let mask = mask32(width) << lsb;
                            (destination & !mask) | ((source & mask32(width)) << lsb)
                        }
                    }
                    2 => {
                        if imms >= immr {
                            (source >> immr) & mask32(imms - immr + 1)
                        } else {
                            let shift = 32 - immr;
                            (source & mask32(imms + 1)) << shift
                        }
                    }
                    _ => panic!("unexpected 32-bit bitfield op {word:#010x}"),
                };
                write_w(&mut regs, rd, result);
            }
        } else if (word & 0xFFE0_8000) == 0x9B20_0000 {
            // SMADDL Xd, Wn, Wm, Xa
            let rm = ((word >> 16) & 0x1F) as usize;
            let ra = ((word >> 10) & 0x1F) as usize;
            let rn = ((word >> 5) & 0x1F) as usize;
            let rd = (word & 0x1F) as usize;
            let product = i64::from(read_w(&regs, rn) as i32) * i64::from(read_w(&regs, rm) as i32);
            let sum = (read_x(&regs, ra) as i64).wrapping_add(product);
            write_x(&mut regs, rd, sum as u64);
        } else if (word & 0xFFC0_0000) == 0xB940_0000 || (word & 0xFFC0_0000) == 0xB900_0000 {
            // LDR / STR (32-bit unsigned offset from host::STATE)
            let is_load = (word >> 22) & 1 == 1;
            let offset = ((word >> 10) & 0xFFF) * 4;
            let rn = ((word >> 5) & 0x1F) as usize;
            let rt = (word & 0x1F) as usize;
            assert_eq!(rn, host::STATE as usize, "unexpected base register in {word:#010x}");
            assert_eq!(offset, offsets::CPSR_OTHER, "unexpected state offset {offset}");
            if is_load {
                write_w(&mut regs, rt, cpsr_other);
            } else {
                cpsr_other = read_w(&regs, rt);
            }
        } else {
            panic!("unhandled ARM64 opcode {word:#010x} at pc={pc}");
        }
        pc = next_pc;
    }

    MachineOutput {
        result: regs[target_register] as u32,
        cpsr_other,
    }
}

fn apply_logical(op: u32, left: u64, right: u64) -> u64 {
    match op {
        0 => left & right,
        1 => left | right,
        2 => left ^ right,
        _ => unreachable!(),
    }
}

fn shift_u32(value: u32, kind: u32, amount: u32) -> u32 {
    if amount == 0 {
        return value;
    }
    match kind {
        0 => value << amount,
        1 => value >> amount,
        2 => ((value as i32) >> amount) as u32,
        3 => value.rotate_right(amount),
        _ => unreachable!(),
    }
}

fn shift_u64(value: u64, kind: u32, amount: u32) -> u64 {
    if amount == 0 {
        return value;
    }
    match kind {
        0 => value << amount,
        1 => value >> amount,
        2 => ((value as i64) >> amount) as u64,
        3 => value.rotate_right(amount),
        _ => unreachable!(),
    }
}

fn mask32(width: u32) -> u32 {
    if width >= 32 {
        u32::MAX
    } else {
        (1u32 << width) - 1
    }
}

fn mask64(width: u32) -> u64 {
    if width >= 64 {
        u64::MAX
    } else {
        (1u64 << width) - 1
    }
}

fn sign_extend_bits(value: u32, width: u32) -> i32 {
    let shift = 32 - width;
    ((value << shift) as i32) >> shift
}

fn sign_extend_u64(value: u64, width: u32) -> u64 {
    let shift = 64 - width;
    (((value << shift) as i64) >> shift) as u64
}

fn decode_logical_imm32(immr: u32, imms: u32) -> u32 {
    let size = if (imms & 0x20) == 0 {
        32
    } else if (imms & 0x10) == 0 {
        16
    } else if (imms & 0x08) == 0 {
        8
    } else if (imms & 0x04) == 0 {
        4
    } else {
        2
    };
    let ones = (imms & (size - 1)) + 1;
    let element_mask = mask32(size);
    let rotation = immr & (size - 1);
    let base = mask32(ones);
    let rotated = if rotation == 0 {
        base
    } else {
        ((base >> rotation) | (base << (size - rotation))) & element_mask
    };
    let mut result = 0u32;
    let mut bit = 0u32;
    while bit < 32 {
        result |= rotated << bit;
        bit += size;
    }
    result
}
