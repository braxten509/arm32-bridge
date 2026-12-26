//! ARM64 Objective-C ABI call trampoline, argument capture, and return-value placement.
//!
//! Used by `super::message` when invoking `NSInvocation` on 64-bit targets, `super::invocation_tests`,
//! and `crate::apple_objects::forward` when capturing/returning forwarded calls. Uses `super::encoding::Type`.
//!
//! Main parts, in order: ABI register/stack constants, `Frame` and `ios_invoke_call` assembly
//! trampoline, public `call`/`capture`/`place_result` functions, and private `widen` helper.

use super::encoding::Type;

const INTEGER_REGISTER_COUNT: usize = 8;
const FLOAT_REGISTER_COUNT: usize = 8;
const RESULT_FLOAT_COUNT: usize = 4;
const DIRECT_STRUCT_MAX_BYTES: usize = 16;
const WORD_BYTES: usize = 8;
const STACK_ALIGN_BYTES: usize = 16;

/// Register and stack transfer buffer read and populated by `ios_invoke_call`.
#[repr(C)]
#[derive(Default)]
struct Frame {
    function: usize,
    integers: [u64; INTEGER_REGISTER_COUNT],
    floats: [u64; FLOAT_REGISTER_COUNT],
    indirect_result: u64,
    stack: usize,
    stack_size: u64,
    result_integers: [u64; 2],
    result_floats: [u64; RESULT_FLOAT_COUNT],
}

std::arch::global_asm!(
    ".globl ios_invoke_call",
    ".p2align 2",
    "ios_invoke_call:",
    ".cfi_startproc",
    "stp x29, x30, [sp, #-32]!",
    ".cfi_def_cfa_offset 32",
    ".cfi_offset x29, -32",
    ".cfi_offset x30, -24",
    "mov x29, sp",
    ".cfi_def_cfa_register x29",
    "str x19, [sp, #16]",
    ".cfi_offset x19, -16",
    "mov x19, x0",
    "ldr x9, [x19, #152]",
    "sub sp, sp, x9",
    "ldr x10, [x19, #144]",
    "mov x11, #0",
    "1:",
    "cmp x11, x9",
    "b.ge 2f",
    "ldr x12, [x10, x11]",
    "str x12, [sp, x11]",
    "add x11, x11, #8",
    "b 1b",
    "2:",
    "ldp d0, d1, [x19, #72]",
    "ldp d2, d3, [x19, #88]",
    "ldp d4, d5, [x19, #104]",
    "ldp d6, d7, [x19, #120]",
    "ldr x8, [x19, #136]",
    "ldr x16, [x19, #0]",
    "ldp x0, x1, [x19, #8]",
    "ldp x2, x3, [x19, #24]",
    "ldp x4, x5, [x19, #40]",
    "ldp x6, x7, [x19, #56]",
    "blr x16",
    "stp x0, x1, [x19, #160]",
    "stp d0, d1, [x19, #176]",
    "stp d2, d3, [x19, #192]",
    "mov sp, x29",
    "ldr x19, [sp, #16]",
    ".cfi_restore x19",
    "ldp x29, x30, [sp], #32",
    ".cfi_def_cfa sp, 0",
    ".cfi_restore x29",
    ".cfi_restore x30",
    "ret",
    ".cfi_endproc",
);

extern "C-unwind" {
    fn ios_invoke_call(frame: *mut Frame);
}

/// Lays out arguments by Apple's ARM64 ABI, calls `function`, and writes the return bytes to `result`.
pub fn call(function: usize, types: &[Type], values: &[Vec<u8>], result_type: &Type, result: &mut [u8]) {
    let mut frame = Frame {
        function,
        ..Default::default()
    };
    let mut stack: Vec<u8> = Vec::new();
    let (mut next_integer, mut next_float) = (0usize, 0usize);
    let mut big_copies: Vec<Vec<u8>> = Vec::new();
    let on_stack = |stack: &mut Vec<u8>, bytes: &[u8], align: usize| {
        let aligned = stack.len().div_ceil(align) * align;
        stack.resize(aligned, 0);
        stack.extend_from_slice(bytes);
    };
    for (value_type, value) in types.iter().zip(values) {
        let mut value = value.clone();
        value.resize(value_type.size.max(1), 0);
        if let Some((count, each)) = value_type.floats {
            if next_float + count <= FLOAT_REGISTER_COUNT {
                for index in 0..count {
                    let mut raw = [0u8; WORD_BYTES];
                    raw[..each].copy_from_slice(&value[index * each..(index + 1) * each]);
                    frame.floats[next_float] = u64::from_le_bytes(raw);
                    next_float += 1;
                }
            } else {
                next_float = FLOAT_REGISTER_COUNT;
                on_stack(&mut stack, &value[..value_type.size], value_type.align);
            }
            continue;
        }
        if value_type.is_struct && value_type.size > DIRECT_STRUCT_MAX_BYTES {
            // Structs larger than 16 bytes pass by pointer to a caller-owned copy.
            big_copies.push(value);
            let pointer = (big_copies.last().unwrap().as_ptr() as u64).to_le_bytes();
            if next_integer < INTEGER_REGISTER_COUNT {
                frame.integers[next_integer] = u64::from_le_bytes(pointer);
                next_integer += 1;
            } else {
                on_stack(&mut stack, &pointer, WORD_BYTES);
            }
            continue;
        }
        if value_type.is_struct {
            let words = value_type.size.div_ceil(WORD_BYTES).max(1);
            if value_type.align == STACK_ALIGN_BYTES && next_integer % 2 == 1 {
                next_integer += 1;
            }
            if next_integer + words <= INTEGER_REGISTER_COUNT {
                for index in 0..words {
                    let end = ((index + 1) * WORD_BYTES).min(value.len());
                    frame.integers[next_integer] = widen(&value[index * WORD_BYTES..end], false);
                    next_integer += 1;
                }
            } else {
                next_integer = INTEGER_REGISTER_COUNT;
                let mut padded = value[..value_type.size].to_vec();
                padded.resize(words * WORD_BYTES, 0);
                on_stack(&mut stack, &padded, value_type.align.max(WORD_BYTES));
            }
            continue;
        }
        let signed = value_type.scalar.map(|(_, is_signed)| is_signed).unwrap_or(false);
        if next_integer < INTEGER_REGISTER_COUNT {
            frame.integers[next_integer] = widen(&value[..value_type.size.clamp(1, WORD_BYTES)], signed);
            next_integer += 1;
        } else {
            on_stack(
                &mut stack,
                &value[..value_type.size.max(1)],
                value_type.size.clamp(1, WORD_BYTES),
            );
        }
    }
    let mut indirect = Vec::new();
    if result_type.is_struct && result_type.size > DIRECT_STRUCT_MAX_BYTES && result_type.floats.is_none() {
        indirect = vec![0u8; result_type.size];
        frame.indirect_result = indirect.as_mut_ptr() as u64;
    }
    let size = stack.len().div_ceil(STACK_ALIGN_BYTES) * STACK_ALIGN_BYTES;
    stack.resize(size, 0);
    frame.stack = stack.as_ptr() as usize;
    frame.stack_size = size as u64;
    unsafe { ios_invoke_call(&mut frame) };
    drop(big_copies);
    let copy_length = result.len().min(result_type.size);
    if !indirect.is_empty() {
        result[..copy_length].copy_from_slice(&indirect[..copy_length]);
    } else if let Some((count, each)) = result_type.floats {
        for index in 0..count.min(RESULT_FLOAT_COUNT) {
            let bytes = frame.result_floats[index].to_le_bytes();
            let offset = index * each;
            if offset + each <= copy_length {
                result[offset..offset + each].copy_from_slice(&bytes[..each]);
            }
        }
    } else {
        let mut raw = [0u8; DIRECT_STRUCT_MAX_BYTES];
        raw[..WORD_BYTES].copy_from_slice(&frame.result_integers[0].to_le_bytes());
        raw[WORD_BYTES..].copy_from_slice(&frame.result_integers[1].to_le_bytes());
        let direct_length = copy_length.min(DIRECT_STRUCT_MAX_BYTES);
        result[..direct_length].copy_from_slice(&raw[..direct_length]);
    }
}

/// Captures each argument's bytes from saved ARM64 registers (`x0`-`x7`, `d0`-`d7`) and `stack`.
pub fn capture(
    types: &[Type],
    integer_registers: &[u64; INTEGER_REGISTER_COUNT],
    float_registers: &[u64; FLOAT_REGISTER_COUNT],
    stack: usize,
) -> Vec<Vec<u8>> {
    let (mut next_integer, mut next_float, mut offset) = (0usize, 0usize, 0usize);
    let mut from_stack = |size: usize, align: usize| -> Vec<u8> {
        let step = align.max(1);
        offset = offset.div_ceil(step) * step;
        let bytes = unsafe { std::slice::from_raw_parts((stack + offset) as *const u8, size) }.to_vec();
        offset += size;
        bytes
    };
    let mut values = Vec::new();
    for value_type in types {
        let mut value = Vec::with_capacity(value_type.size.max(WORD_BYTES));
        if let Some((count, each)) = value_type.floats {
            if next_float + count <= FLOAT_REGISTER_COUNT {
                for index in 0..count {
                    value.extend_from_slice(&float_registers[next_float + index].to_le_bytes()[..each]);
                }
                next_float += count;
            } else {
                next_float = FLOAT_REGISTER_COUNT;
                value = from_stack(value_type.size, value_type.align);
            }
        } else if value_type.is_struct && value_type.size > DIRECT_STRUCT_MAX_BYTES {
            // Structs larger than 16 bytes arrive by pointer to the caller's copy.
            let pointer = if next_integer < INTEGER_REGISTER_COUNT {
                next_integer += 1;
                integer_registers[next_integer - 1] as usize
            } else {
                usize::from_le_bytes(from_stack(WORD_BYTES, WORD_BYTES).try_into().unwrap())
            };
            value = unsafe { std::slice::from_raw_parts(pointer as *const u8, value_type.size) }.to_vec();
        } else if value_type.is_struct {
            let words = value_type.size.div_ceil(WORD_BYTES).max(1);
            if value_type.align == STACK_ALIGN_BYTES && next_integer % 2 == 1 {
                next_integer += 1;
            }
            if next_integer + words <= INTEGER_REGISTER_COUNT {
                for index in 0..words {
                    value.extend_from_slice(&integer_registers[next_integer + index].to_le_bytes());
                }
                next_integer += words;
            } else {
                next_integer = INTEGER_REGISTER_COUNT;
                value = from_stack(words * WORD_BYTES, value_type.align.max(WORD_BYTES));
            }
        } else if next_integer < INTEGER_REGISTER_COUNT {
            value.extend_from_slice(&integer_registers[next_integer].to_le_bytes());
            next_integer += 1;
        } else {
            value = from_stack(value_type.size.max(1), value_type.size.clamp(1, WORD_BYTES));
        }
        value.resize(value_type.size.max(WORD_BYTES), 0);
        values.push(value);
    }
    values
}

/// Writes an ARM64 callee return value into `indirect_buffer` (`x8`), `result_floats`, or `result_integers`.
pub fn place_result(
    value_type: &Type,
    bytes: &[u8],
    indirect_buffer: usize,
    result_integers: &mut [u64; 2],
    result_floats: &mut [u64; RESULT_FLOAT_COUNT],
) {
    let mut bytes = bytes.to_vec();
    bytes.resize(value_type.size.max(DIRECT_STRUCT_MAX_BYTES), 0);
    if value_type.is_void {
        return;
    }
    if let Some((count, each)) = value_type.floats {
        for index in 0..count.min(RESULT_FLOAT_COUNT) {
            let mut raw = [0u8; WORD_BYTES];
            raw[..each].copy_from_slice(&bytes[index * each..(index + 1) * each]);
            result_floats[index] = u64::from_le_bytes(raw);
        }
    } else if value_type.is_struct && value_type.size > DIRECT_STRUCT_MAX_BYTES {
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), indirect_buffer as *mut u8, value_type.size) };
    } else {
        let mut value = u64::from_le_bytes(bytes[..WORD_BYTES].try_into().unwrap());
        // ARM64 leaves small signed returns sign-extended to 32 bits and unsigned ones zero-extended.
        if let Some((false, signed)) = value_type.scalar {
            if value_type.size < 4 {
                let shift = 64 - 8 * value_type.size;
                if signed {
                    value = (((value << shift) as i64) >> shift) as u64;
                }
                value &= u64::from(u32::MAX);
            }
        }
        result_integers[0] = value;
        result_integers[1] = u64::from_le_bytes(bytes[WORD_BYTES..DIRECT_STRUCT_MAX_BYTES].try_into().unwrap());
    }
}

fn widen(bytes: &[u8], signed: bool) -> u64 {
    let mut raw = [0u8; WORD_BYTES];
    let length = bytes.len().min(WORD_BYTES);
    raw[..length].copy_from_slice(&bytes[..length]);
    let value = u64::from_le_bytes(raw);
    // Apple's iOS ARM64 ABI sign-extends small signed integer arguments to 32 bits in the caller.
    match (bytes.len(), signed) {
        (1, true) => value as u8 as i8 as i32 as u32 as u64,
        (2, true) => value as u16 as i16 as i32 as u32 as u64,
        _ => value,
    }
}
