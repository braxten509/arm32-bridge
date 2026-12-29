//! Walking a call stack step by step: `unw_getcontext`, `unw_step` and the calls around them (`libunwind.h`).
//!
//! Used by `super::register`. Uses `super::atomics_and_jumps::read_frame_safely` to read a stack that may be damaged,
//! and `crate::loader::{images, nearest_symbol}` for the names of functions.
//!
//! Every function Apple's compiler makes keeps its caller's frame address and return address together, each pair
//! pointing at the next, so a step is reading one pair. The registers a function saved for itself are not brought back:
//! crash reporters ask for the instruction, stack and frame addresses only.
//!
//! Main parts, in order: Apple's numbers and the layout of a context, the assembly that takes the registers,
//! `register`, the C entry points, and the helpers.

use super::atomics_and_jumps::read_frame_safely;
use crate::loader::symbols::Registry;
use crate::loader::{images, nearest_symbol};

const SUCCESS: i32 = 0;
/// `unw_step`: there is one more caller.
const ONE_MORE: i32 = 1;
const ERROR_NO_MEMORY: i32 = -6541;
const ERROR_BAD_REGISTER: i32 = -6542;
const ERROR_INVALID: i32 = -6547;
const ERROR_NO_INFORMATION: i32 = -6549;

const REGISTER_INSTRUCTION: i32 = -1;
const REGISTER_STACK: i32 = -2;
const REGISTER_FRAME: i32 = 29;
const REGISTER_LINK: i32 = 30;
const REGISTER_STACK_NUMBER: i32 = 31;
const REGISTER_INSTRUCTION_NUMBER: i32 = 32;
const FIRST_FLOAT_REGISTER: i32 = 64;
const FLOAT_REGISTERS: usize = 32;
const PLAIN_REGISTERS: usize = 33;

/// The bits of an address; a signed return address carries its signature above them.
const ADDRESS_BITS: usize = 0x0000_ffff_ffff_ffff;
/// The bytes of a saved frame address and return address.
const FRAME_RECORD_BYTES: usize = 16;

/// The start of both `unw_context_t` and `unw_cursor_t`, which have more room than this.
#[repr(C)]
#[derive(Clone, Copy)]
struct Registers {
    /// x0 to x30, then the stack and the instruction address.
    plain: [usize; PLAIN_REGISTERS],
    unused: usize,
    float: [f64; FLOAT_REGISTERS],
}

/// `unw_proc_info_t`.
#[repr(C)]
struct FunctionFacts {
    start: usize,
    end: usize,
    language_data: usize,
    handler: usize,
    global_pointer: usize,
    flags: usize,
    format: u32,
    unwind_info_size: u32,
    unwind_info: usize,
    extra: usize,
}

#[cfg(target_arch = "aarch64")]
std::arch::global_asm!(
    ".globl ios_unw_getcontext",
    ".p2align 2",
    "ios_unw_getcontext:",
    "stp x0, x1, [x0, #0]",
    "stp x2, x3, [x0, #16]",
    "stp x4, x5, [x0, #32]",
    "stp x6, x7, [x0, #48]",
    "stp x8, x9, [x0, #64]",
    "stp x10, x11, [x0, #80]",
    "stp x12, x13, [x0, #96]",
    "stp x14, x15, [x0, #112]",
    "stp x16, x17, [x0, #128]",
    "stp x18, x19, [x0, #144]",
    "stp x20, x21, [x0, #160]",
    "stp x22, x23, [x0, #176]",
    "stp x24, x25, [x0, #192]",
    "stp x26, x27, [x0, #208]",
    "stp x28, x29, [x0, #224]",
    "mov x1, sp",
    "stp x30, x1, [x0, #240]",
    // The place the caller goes on at.
    "str x30, [x0, #256]",
    "stp d0, d1, [x0, #272]",
    "stp d2, d3, [x0, #288]",
    "stp d4, d5, [x0, #304]",
    "stp d6, d7, [x0, #320]",
    "stp d8, d9, [x0, #336]",
    "stp d10, d11, [x0, #352]",
    "stp d12, d13, [x0, #368]",
    "stp d14, d15, [x0, #384]",
    "stp d16, d17, [x0, #400]",
    "stp d18, d19, [x0, #416]",
    "stp d20, d21, [x0, #432]",
    "stp d22, d23, [x0, #448]",
    "stp d24, d25, [x0, #464]",
    "stp d26, d27, [x0, #480]",
    "stp d28, d29, [x0, #496]",
    "add x1, x0, #512",
    "stp d30, d31, [x1]",
    "mov x0, #0",
    "ret",
);

extern "C" {
    fn ios_unw_getcontext(context: *mut Registers) -> i32;
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("unw_getcontext", ios_unw_getcontext as usize);
    registry.function("unw_init_local", start_walk as usize);
    registry.function("unw_step", step as usize);
    registry.function("unw_get_reg", read_register as usize);
    registry.function("unw_set_reg", write_register as usize);
    registry.function("unw_get_fpreg", read_float_register as usize);
    registry.function("unw_set_fpreg", write_float_register as usize);
    registry.function("unw_is_fpreg", is_float_register as usize);
    registry.function("unw_is_signal_frame", is_signal_frame as usize);
    registry.function("unw_get_proc_info", function_facts as usize);
    registry.function("unw_get_proc_name", function_name as usize);
}

unsafe extern "C" fn start_walk(cursor: *mut Registers, context: *const Registers) -> i32 {
    cursor.write(context.read());
    SUCCESS
}

/// Goes to the caller; 0 when there is none.
unsafe extern "C" fn step(cursor: *mut Registers) -> i32 {
    let registers = &mut *cursor;
    let frame = registers.plain[REGISTER_FRAME as usize];
    if frame == 0 || !frame.is_multiple_of(std::mem::size_of::<usize>()) {
        return SUCCESS;
    }
    let Some([next_frame, back_to]) = read_frame_safely(frame) else {
        return SUCCESS;
    };
    let back_to = back_to & ADDRESS_BITS;
    // The stack grows down, so a caller's frame lies higher; anything else is a damaged stack.
    if back_to == 0 || (next_frame != 0 && next_frame <= frame) {
        return SUCCESS;
    }
    registers.plain[REGISTER_FRAME as usize] = next_frame;
    registers.plain[REGISTER_LINK as usize] = back_to;
    registers.plain[REGISTER_STACK_NUMBER as usize] = frame + FRAME_RECORD_BYTES;
    registers.plain[REGISTER_INSTRUCTION_NUMBER as usize] = back_to;
    ONE_MORE
}

unsafe extern "C" fn read_register(cursor: *const Registers, number: i32, value: *mut usize) -> i32 {
    let Some(place) = plain_place(number) else {
        return ERROR_BAD_REGISTER;
    };
    *value = (*cursor).plain[place];
    SUCCESS
}

unsafe extern "C" fn write_register(cursor: *mut Registers, number: i32, value: usize) -> i32 {
    let Some(place) = plain_place(number) else {
        return ERROR_BAD_REGISTER;
    };
    (*cursor).plain[place] = value;
    SUCCESS
}

unsafe extern "C" fn read_float_register(cursor: *const Registers, number: i32, value: *mut f64) -> i32 {
    let Some(place) = float_place(number) else {
        return ERROR_BAD_REGISTER;
    };
    *value = (*cursor).float[place];
    SUCCESS
}

unsafe extern "C" fn write_float_register(cursor: *mut Registers, number: i32, value: f64) -> i32 {
    let Some(place) = float_place(number) else {
        return ERROR_BAD_REGISTER;
    };
    (*cursor).float[place] = value;
    SUCCESS
}

extern "C" fn is_float_register(_cursor: *const Registers, number: i32) -> i32 {
    i32::from(float_place(number).is_some())
}

extern "C" fn is_signal_frame(_cursor: *const Registers) -> i32 {
    0
}

/// Where the function the cursor is in starts. The game's own files have no list of where functions end.
unsafe extern "C" fn function_facts(cursor: *const Registers, facts: *mut FunctionFacts) -> i32 {
    let address = (*cursor).plain[REGISTER_INSTRUCTION_NUMBER as usize];
    let Some((start, _)) = function_at(address) else {
        return ERROR_NO_INFORMATION;
    };
    facts.write(FunctionFacts {
        start,
        end: address + 1,
        language_data: 0,
        handler: 0,
        global_pointer: 0,
        flags: 0,
        format: 0,
        unwind_info_size: 0,
        unwind_info: 0,
        extra: 0,
    });
    SUCCESS
}

/// Writes the function's name, cut off when the room is too small, and how far into it the cursor is.
unsafe extern "C" fn function_name(
    cursor: *const Registers,
    text: *mut libc::c_char,
    room: usize,
    offset: *mut usize,
) -> i32 {
    if text.is_null() || room == 0 {
        return ERROR_INVALID;
    }
    let address = (*cursor).plain[REGISTER_INSTRUCTION_NUMBER as usize];
    let Some((start, name)) = function_at(address) else {
        return ERROR_NO_INFORMATION;
    };
    let length = name.len().min(room - 1);
    std::ptr::copy_nonoverlapping(name.as_ptr(), text.cast(), length);
    *text.add(length) = 0;
    if !offset.is_null() {
        *offset = address - start;
    }
    if length < name.len() {
        ERROR_NO_MEMORY
    } else {
        SUCCESS
    }
}

/// The game's function at an address: where it starts, and its name as a C programmer writes it.
fn function_at(address: usize) -> Option<(usize, &'static str)> {
    let loaded = images::image_containing(address)?;
    let (start, name) = nearest_symbol(loaded, address)?;
    let name = name.strip_prefix('_').unwrap_or(name);
    Some(((start.wrapping_add(loaded.slide)) as usize, name))
}

fn plain_place(number: i32) -> Option<usize> {
    match number {
        REGISTER_INSTRUCTION => Some(REGISTER_INSTRUCTION_NUMBER as usize),
        REGISTER_STACK => Some(REGISTER_STACK_NUMBER as usize),
        0..=REGISTER_INSTRUCTION_NUMBER => Some(number as usize),
        _ => None,
    }
}

fn float_place(number: i32) -> Option<usize> {
    let place = usize::try_from(number.checked_sub(FIRST_FLOAT_REGISTER)?).ok()?;
    (place < FLOAT_REGISTERS).then_some(place)
}
