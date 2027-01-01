//! Apple ARM64 `libffi` call engine (`ffi_prep_cif`, `ffi_prep_cif_var`, `ffi_call`, `ffi_type_*`).
//!
//! Used by `super::register` and `super::foreign_closures` for runtimes such as NativeScript,
//! Python, Ruby, and dynamic bridges that construct C/Objective-C calls at runtime. Uses
//! `super::foreign_closures` and `crate::loader::symbols::Registry`.
//!
//! Follows Apple's ARM64 ABI: fixed arguments in `x0..x7` / `v0..v7` with naturally aligned fixed
//! stack spill, HFA structs (1..=4 floats or doubles) in `v0..v7`, structs > 16 bytes by pointer
//! (and `x8` indirect return), and variadic arguments strictly on the stack in 8-byte slots.
//!
//! Main parts, in order: `libffi` C types and static `ffi_type_*` globals, ARM64 call trampoline
//! assembly, ABI layout and HFA classification, `ffi_prep_cif`/`ffi_call`, and `register`.

use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr;

use super::foreign_closures;
use crate::loader::symbols::Registry;

const FFI_TYPE_VOID: u16 = 0;
const FFI_TYPE_INT: u16 = 1;
pub(super) const FFI_TYPE_FLOAT: u16 = 2;
pub(super) const FFI_TYPE_DOUBLE: u16 = 3;
pub(super) const FFI_TYPE_LONGDOUBLE: u16 = 4;
const FFI_TYPE_UINT8: u16 = 5;
const FFI_TYPE_SINT8: u16 = 6;
const FFI_TYPE_UINT16: u16 = 7;
const FFI_TYPE_SINT16: u16 = 8;
const FFI_TYPE_UINT32: u16 = 9;
const FFI_TYPE_SINT32: u16 = 10;
const FFI_TYPE_UINT64: u16 = 11;
const FFI_TYPE_SINT64: u16 = 12;
pub(super) const FFI_TYPE_STRUCT: u16 = 13;
const FFI_TYPE_POINTER: u16 = 14;
pub(super) const FFI_TYPE_COMPLEX: u16 = 15;

pub(super) const FFI_OK: i32 = 0;
pub(super) const FFI_BAD_TYPEDEF: i32 = 1;
pub(super) const FFI_BAD_ABI: i32 = 2;

/// `FFI_SYSV` / `FFI_DEFAULT_ABI` on ARM64.
pub(super) const FFI_SYSV: u32 = 1;
/// Internal `cif.flags` bit recording that `ffi_prep_cif_var` prepared this CIF.
pub(super) const CIF_FLAG_VARIADIC: u32 = 1 << 31;

pub(super) const MAX_GENERAL_REGISTERS: usize = 8;
pub(super) const MAX_VECTOR_REGISTERS: usize = 8;
const MAX_HFA_ELEMENTS: usize = 4;
pub(super) const CLOSURE_MINIMUM_BYTES: usize = 48;

/// Standard `libffi` `ffi_type` descriptor.
#[repr(C)]
pub struct FfiType {
    pub size: usize,
    pub alignment: u16,
    pub kind: u16,
    pub elements: *mut *mut FfiType,
}

unsafe impl Sync for FfiType {}

/// Apple ARM64 `ffi_cif` (with `aarch64_nfixedargs` from Darwin's `ffitarget.h`).
#[repr(C)]
pub struct FfiCif {
    pub abi: u32,
    pub nargs: u32,
    pub arg_types: *mut *mut FfiType,
    pub rtype: *mut FfiType,
    pub bytes: u32,
    pub flags: u32,
    pub aarch64_nfixedargs: u32,
}

/// Register save/restore frame shared with the ARM64 call and closure assembly trampolines.
#[repr(C, align(16))]
#[derive(Default)]
pub(super) struct CallFrame {
    pub general: [u64; MAX_GENERAL_REGISTERS],
    pub vector: [[u64; 2]; MAX_VECTOR_REGISTERS],
    pub indirect_return: u64,
}

const _: () = {
    assert!(offset_of!(CallFrame, general) == 0);
    assert!(offset_of!(CallFrame, vector) == 64);
    assert!(offset_of!(CallFrame, indirect_return) == 192);
};

const fn primitive_type(size: usize, alignment: u16, kind: u16) -> FfiType {
    FfiType {
        size,
        alignment,
        kind,
        elements: ptr::null_mut(),
    }
}

static FFI_TYPE_VOID_DATA: FfiType = primitive_type(1, 1, FFI_TYPE_VOID);
static FFI_TYPE_UINT8_DATA: FfiType = primitive_type(1, 1, FFI_TYPE_UINT8);
static FFI_TYPE_SINT8_DATA: FfiType = primitive_type(1, 1, FFI_TYPE_SINT8);
static FFI_TYPE_UINT16_DATA: FfiType = primitive_type(2, 2, FFI_TYPE_UINT16);
static FFI_TYPE_SINT16_DATA: FfiType = primitive_type(2, 2, FFI_TYPE_SINT16);
static FFI_TYPE_UINT32_DATA: FfiType = primitive_type(4, 4, FFI_TYPE_UINT32);
static FFI_TYPE_SINT32_DATA: FfiType = primitive_type(4, 4, FFI_TYPE_SINT32);
static FFI_TYPE_UINT64_DATA: FfiType = primitive_type(8, 8, FFI_TYPE_UINT64);
static FFI_TYPE_SINT64_DATA: FfiType = primitive_type(8, 8, FFI_TYPE_SINT64);
static FFI_TYPE_FLOAT_DATA: FfiType = primitive_type(4, 4, FFI_TYPE_FLOAT);
static FFI_TYPE_DOUBLE_DATA: FfiType = primitive_type(8, 8, FFI_TYPE_DOUBLE);
static FFI_TYPE_LONGDOUBLE_DATA: FfiType = primitive_type(8, 8, FFI_TYPE_LONGDOUBLE);
static FFI_TYPE_POINTER_DATA: FfiType = primitive_type(8, 8, FFI_TYPE_POINTER);
static FFI_TYPE_COMPLEX_FLOAT_DATA: FfiType = primitive_type(8, 4, FFI_TYPE_COMPLEX);
static FFI_TYPE_COMPLEX_DOUBLE_DATA: FfiType = primitive_type(16, 8, FFI_TYPE_COMPLEX);

std::arch::global_asm!(
    // void gamebridge_ffi_call_raw(CallFrame *frame, usize function, usize stack_bytes, const u8 *stack_data)
    ".globl gamebridge_ffi_call_raw",
    ".p2align 2",
    "gamebridge_ffi_call_raw:",
    "stp x29, x30, [sp, #-32]!",
    "stp x19, x20, [sp, #16]",
    "mov x29, sp",
    "mov x19, x0",
    "mov x20, x1",
    "cbz x2, .Lgb_ffi_no_stack",
    "sub sp, sp, x2",
    "mov x4, sp",
    "mov x5, x3",
    "mov x6, x2",
    ".Lgb_ffi_copy_loop:",
    "ldr x7, [x5], #8",
    "str x7, [x4], #8",
    "subs x6, x6, #8",
    "b.ne .Lgb_ffi_copy_loop",
    ".Lgb_ffi_no_stack:",
    "ldp q0, q1, [x19, #64]",
    "ldp q2, q3, [x19, #96]",
    "ldp q4, q5, [x19, #128]",
    "ldp q6, q7, [x19, #160]",
    "ldr x8, [x19, #192]",
    "ldp x0, x1, [x19, #0]",
    "ldp x2, x3, [x19, #16]",
    "ldp x4, x5, [x19, #32]",
    "ldp x6, x7, [x19, #48]",
    "blr x20",
    "stp x0, x1, [x19, #0]",
    "stp q0, q1, [x19, #64]",
    "stp q2, q3, [x19, #96]",
    "mov sp, x29",
    "ldp x19, x20, [sp, #16]",
    "ldp x29, x30, [sp], #32",
    "ret",
);

extern "C" {
    fn gamebridge_ffi_call_raw(frame: *mut CallFrame, function: usize, stack_bytes: usize, stack_data: *const u8);
}

/// Homogeneous Floating-Point Aggregate classification for ARM64 structs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HfaKind {
    Float(usize),
    Double(usize),
}

/// Initializes a struct `FfiType`'s `size` and `alignment` when callers leave them zero.
unsafe fn ensure_type_layout(type_pointer: *mut FfiType) -> Result<(usize, usize), i32> {
    if type_pointer.is_null() {
        return Err(FFI_BAD_TYPEDEF);
    }
    let ffi_type = &mut *type_pointer;
    if ffi_type.kind == FFI_TYPE_STRUCT && (ffi_type.size == 0 || ffi_type.alignment == 0) {
        if ffi_type.elements.is_null() {
            return Err(FFI_BAD_TYPEDEF);
        }
        let mut offset = 0usize;
        let mut max_align = 1usize;
        let mut cursor = ffi_type.elements;
        while !(*cursor).is_null() {
            let (element_size, element_align) = ensure_type_layout(*cursor)?;
            let align = element_align.max(1);
            offset = offset.next_multiple_of(align) + element_size;
            max_align = max_align.max(align);
            cursor = cursor.add(1);
        }
        ffi_type.alignment = max_align as u16;
        ffi_type.size = offset.next_multiple_of(max_align);
    }
    Ok((ffi_type.size, (ffi_type.alignment as usize).max(1)))
}

/// Checks whether `ffi_type` is an ARM64 HFA of 1..=4 `float` or 1..=4 `double` fields.
pub(super) unsafe fn classify_hfa(ffi_type: *const FfiType) -> Option<HfaKind> {
    if ffi_type.is_null() {
        return None;
    }
    let kind = (*ffi_type).kind;
    if kind == FFI_TYPE_COMPLEX {
        return match (*ffi_type).size {
            8 => Some(HfaKind::Float(2)),
            16 => Some(HfaKind::Double(2)),
            _ => None,
        };
    }
    if kind != FFI_TYPE_STRUCT || (*ffi_type).elements.is_null() {
        return None;
    }
    let mut base: Option<u16> = None;
    let mut count = 0usize;
    if !collect_hfa_leaves(ffi_type, &mut base, &mut count) || count == 0 || count > MAX_HFA_ELEMENTS {
        return None;
    }
    let element_kind = base?;
    let element_size = if element_kind == FFI_TYPE_FLOAT { 4 } else { 8 };
    if (*ffi_type).size != count * element_size {
        return None;
    }
    Some(if element_kind == FFI_TYPE_FLOAT {
        HfaKind::Float(count)
    } else {
        HfaKind::Double(count)
    })
}

unsafe fn collect_hfa_leaves(ffi_type: *const FfiType, base: &mut Option<u16>, count: &mut usize) -> bool {
    match (*ffi_type).kind {
        FFI_TYPE_FLOAT => {
            if base.is_some_and(|existing| existing != FFI_TYPE_FLOAT) {
                return false;
            }
            *base = Some(FFI_TYPE_FLOAT);
            *count += 1;
            *count <= MAX_HFA_ELEMENTS
        }
        FFI_TYPE_DOUBLE | FFI_TYPE_LONGDOUBLE => {
            if base.is_some_and(|existing| existing != FFI_TYPE_DOUBLE) {
                return false;
            }
            *base = Some(FFI_TYPE_DOUBLE);
            *count += 1;
            *count <= MAX_HFA_ELEMENTS
        }
        FFI_TYPE_STRUCT => {
            if (*ffi_type).elements.is_null() {
                return false;
            }
            let mut cursor = (*ffi_type).elements;
            while !(*cursor).is_null() {
                if !collect_hfa_leaves(*cursor, base, count) {
                    return false;
                }
                cursor = cursor.add(1);
            }
            true
        }
        FFI_TYPE_COMPLEX => {
            let element = if (*ffi_type).size == 8 {
                FFI_TYPE_FLOAT
            } else {
                FFI_TYPE_DOUBLE
            };
            if base.is_some_and(|existing| existing != element) {
                return false;
            }
            *base = Some(element);
            *count += 2;
            *count <= MAX_HFA_ELEMENTS
        }
        _ => false,
    }
}

/// Reads an integer/pointer argument value extended to 64 bits for ARM64 register passing.
unsafe fn read_extended_word(ffi_type: *const FfiType, source: *const c_void) -> u64 {
    match (*ffi_type).kind {
        FFI_TYPE_UINT8 => *(source as *const u8) as u64,
        FFI_TYPE_SINT8 => *(source as *const i8) as i64 as u64,
        FFI_TYPE_UINT16 => *(source as *const u16) as u64,
        FFI_TYPE_SINT16 => *(source as *const i16) as i64 as u64,
        FFI_TYPE_UINT32 => *(source as *const u32) as u64,
        FFI_TYPE_SINT32 | FFI_TYPE_INT => *(source as *const i32) as i64 as u64,
        FFI_TYPE_UINT64 | FFI_TYPE_SINT64 | FFI_TYPE_POINTER => *(source as *const u64),
        _ => 0,
    }
}

/// Writes a 64-bit return register into `rvalue` using libffi's promoted `ffi_arg` convention.
unsafe fn write_return_value(rtype: *const FfiType, frame: &CallFrame, rvalue: *mut c_void) {
    if rvalue.is_null() || rtype.is_null() {
        return;
    }
    match (*rtype).kind {
        FFI_TYPE_VOID => {}
        FFI_TYPE_UINT8 => *(rvalue as *mut u64) = (frame.general[0] as u8) as u64,
        FFI_TYPE_SINT8 => *(rvalue as *mut i64) = (frame.general[0] as i8) as i64,
        FFI_TYPE_UINT16 => *(rvalue as *mut u64) = (frame.general[0] as u16) as u64,
        FFI_TYPE_SINT16 => *(rvalue as *mut i64) = (frame.general[0] as i16) as i64,
        FFI_TYPE_UINT32 => *(rvalue as *mut u64) = (frame.general[0] as u32) as u64,
        FFI_TYPE_SINT32 | FFI_TYPE_INT => *(rvalue as *mut i64) = (frame.general[0] as i32) as i64,
        FFI_TYPE_UINT64 | FFI_TYPE_SINT64 | FFI_TYPE_POINTER => *(rvalue as *mut u64) = frame.general[0],
        FFI_TYPE_FLOAT => *(rvalue as *mut u32) = frame.vector[0][0] as u32,
        FFI_TYPE_DOUBLE | FFI_TYPE_LONGDOUBLE => *(rvalue as *mut u64) = frame.vector[0][0],
        FFI_TYPE_STRUCT | FFI_TYPE_COMPLEX => {
            if let Some(hfa) = classify_hfa(rtype) {
                match hfa {
                    HfaKind::Float(count) => {
                        for index in 0..count {
                            (rvalue as *mut u32).add(index).write(frame.vector[index][0] as u32);
                        }
                    }
                    HfaKind::Double(count) => {
                        for index in 0..count {
                            (rvalue as *mut u64).add(index).write(frame.vector[index][0]);
                        }
                    }
                }
            } else if (*rtype).size <= 16 {
                let mut raw = [0u8; 16];
                raw[0..8].copy_from_slice(&frame.general[0].to_le_bytes());
                raw[8..16].copy_from_slice(&frame.general[1].to_le_bytes());
                ptr::copy_nonoverlapping(raw.as_ptr(), rvalue as *mut u8, (*rtype).size);
            }
        }
        _ => {}
    }
}

/// Copies a closure callback's `rvalue` buffer into `frame` return registers.
pub(super) unsafe fn load_closure_return(rtype: *const FfiType, rvalue: *const c_void, frame: &mut CallFrame) {
    if rvalue.is_null() || rtype.is_null() {
        return;
    }
    match (*rtype).kind {
        FFI_TYPE_VOID => {}
        FFI_TYPE_UINT8 => frame.general[0] = (*(rvalue as *const u64) as u8) as u64,
        FFI_TYPE_SINT8 => frame.general[0] = (*(rvalue as *const i64) as i8) as i64 as u64,
        FFI_TYPE_UINT16 => frame.general[0] = (*(rvalue as *const u64) as u16) as u64,
        FFI_TYPE_SINT16 => frame.general[0] = (*(rvalue as *const i64) as i16) as i64 as u64,
        FFI_TYPE_UINT32 => frame.general[0] = (*(rvalue as *const u64) as u32) as u64,
        FFI_TYPE_SINT32 | FFI_TYPE_INT => frame.general[0] = (*(rvalue as *const i64) as i32) as i64 as u64,
        FFI_TYPE_UINT64 | FFI_TYPE_SINT64 | FFI_TYPE_POINTER => frame.general[0] = *(rvalue as *const u64),
        FFI_TYPE_FLOAT => frame.vector[0][0] = *(rvalue as *const u32) as u64,
        FFI_TYPE_DOUBLE | FFI_TYPE_LONGDOUBLE => frame.vector[0][0] = *(rvalue as *const u64),
        FFI_TYPE_STRUCT | FFI_TYPE_COMPLEX => {
            if let Some(hfa) = classify_hfa(rtype) {
                match hfa {
                    HfaKind::Float(count) => {
                        for index in 0..count {
                            frame.vector[index][0] = (rvalue as *const u32).add(index).read() as u64;
                        }
                    }
                    HfaKind::Double(count) => {
                        for index in 0..count {
                            frame.vector[index][0] = (rvalue as *const u64).add(index).read();
                        }
                    }
                }
            } else if (*rtype).size <= 16 {
                let mut raw = [0u8; 16];
                ptr::copy_nonoverlapping(rvalue as *const u8, raw.as_mut_ptr(), (*rtype).size);
                frame.general[0] = u64::from_le_bytes(raw[0..8].try_into().unwrap());
                frame.general[1] = u64::from_le_bytes(raw[8..16].try_into().unwrap());
            }
        }
        _ => {}
    }
}

fn push_stack_bytes(stack: &mut Vec<u8>, alignment: usize, data: &[u8]) {
    let aligned = stack.len().next_multiple_of(alignment.max(1));
    stack.resize(aligned, 0);
    stack.extend_from_slice(data);
}

unsafe fn prepare_cif_common(
    cif: *mut FfiCif,
    abi: u32,
    nfixed: u32,
    ntotal: u32,
    rtype: *mut FfiType,
    arg_types: *mut *mut FfiType,
    variadic: bool,
) -> i32 {
    if cif.is_null() || rtype.is_null() || (ntotal > 0 && arg_types.is_null()) {
        return FFI_BAD_TYPEDEF;
    }
    if abi != FFI_SYSV {
        return FFI_BAD_ABI;
    }
    if let Err(code) = ensure_type_layout(rtype) {
        return code;
    }
    let mut stack_estimate = 0usize;
    for index in 0..ntotal as usize {
        let (size, align) = match ensure_type_layout(*arg_types.add(index)) {
            Ok(layout) => layout,
            Err(code) => return code,
        };
        stack_estimate = stack_estimate.next_multiple_of(align.max(8)) + size.max(8).next_multiple_of(8);
    }
    (*cif).abi = abi;
    (*cif).nargs = ntotal;
    (*cif).arg_types = arg_types;
    (*cif).rtype = rtype;
    (*cif).bytes = stack_estimate.next_multiple_of(16) as u32;
    (*cif).flags = if variadic { CIF_FLAG_VARIADIC } else { 0 };
    (*cif).aarch64_nfixedargs = nfixed;
    FFI_OK
}

unsafe extern "C" fn ffi_prep_cif(
    cif: *mut FfiCif,
    abi: u32,
    nargs: u32,
    rtype: *mut FfiType,
    arg_types: *mut *mut FfiType,
) -> i32 {
    prepare_cif_common(cif, abi, nargs, nargs, rtype, arg_types, false)
}

unsafe extern "C" fn ffi_prep_cif_var(
    cif: *mut FfiCif,
    abi: u32,
    nfixedargs: u32,
    ntotalargs: u32,
    rtype: *mut FfiType,
    arg_types: *mut *mut FfiType,
) -> i32 {
    if nfixedargs > ntotalargs {
        return FFI_BAD_TYPEDEF;
    }
    prepare_cif_common(cif, abi, nfixedargs, ntotalargs, rtype, arg_types, true)
}

unsafe extern "C" fn ffi_call(cif: *mut FfiCif, function: usize, rvalue: *mut c_void, avalues: *mut *mut c_void) {
    if cif.is_null() || function == 0 {
        return;
    }
    let nargs = (*cif).nargs as usize;
    let nfixed = if (*cif).flags & CIF_FLAG_VARIADIC != 0 {
        ((*cif).aarch64_nfixedargs as usize).min(nargs)
    } else {
        nargs
    };
    let rtype = (*cif).rtype;
    let mut frame = CallFrame::default();
    let mut scratch_return = Vec::new();
    let indirect_struct = !rtype.is_null()
        && matches!((*rtype).kind, FFI_TYPE_STRUCT | FFI_TYPE_COMPLEX)
        && classify_hfa(rtype).is_none()
        && (*rtype).size > 16;
    if indirect_struct {
        frame.indirect_return = if !rvalue.is_null() {
            rvalue as usize as u64
        } else {
            scratch_return.resize((*rtype).size, 0u8);
            scratch_return.as_mut_ptr() as usize as u64
        };
    }

    let mut next_general = 0usize;
    let mut next_vector = 0usize;
    let mut stack = Vec::<u8>::new();
    let mut large_copies: Vec<Vec<u8>> = Vec::new();

    for index in 0..nargs {
        let argument_type = *(*cif).arg_types.add(index);
        let argument_pointer = *avalues.add(index);
        let is_variadic = index >= nfixed;
        let kind = (*argument_type).kind;
        let size = (*argument_type).size;
        let align = ((*argument_type).alignment as usize).max(1);

        if is_variadic {
            let slot_align = align.max(8);
            match kind {
                FFI_TYPE_STRUCT | FFI_TYPE_COMPLEX if classify_hfa(argument_type).is_none() && size > 16 => {
                    let mut copy = vec![0u8; size];
                    ptr::copy_nonoverlapping(argument_pointer as *const u8, copy.as_mut_ptr(), size);
                    let address = copy.as_ptr() as usize as u64;
                    large_copies.push(copy);
                    push_stack_bytes(&mut stack, 8, &address.to_le_bytes());
                }
                FFI_TYPE_STRUCT | FFI_TYPE_COMPLEX => {
                    let mut slot = vec![0u8; size.max(8).next_multiple_of(8)];
                    ptr::copy_nonoverlapping(argument_pointer as *const u8, slot.as_mut_ptr(), size);
                    push_stack_bytes(&mut stack, slot_align, &slot);
                }
                FFI_TYPE_FLOAT => push_stack_bytes(
                    &mut stack,
                    slot_align,
                    &((*(argument_pointer as *const u32)) as u64).to_le_bytes(),
                ),
                FFI_TYPE_DOUBLE | FFI_TYPE_LONGDOUBLE => push_stack_bytes(
                    &mut stack,
                    slot_align,
                    &(*(argument_pointer as *const u64)).to_le_bytes(),
                ),
                _ => push_stack_bytes(
                    &mut stack,
                    slot_align,
                    &read_extended_word(argument_type, argument_pointer).to_le_bytes(),
                ),
            }
            continue;
        }

        match kind {
            FFI_TYPE_FLOAT if next_vector < MAX_VECTOR_REGISTERS => {
                frame.vector[next_vector][0] = *(argument_pointer as *const u32) as u64;
                next_vector += 1;
            }
            FFI_TYPE_FLOAT => push_stack_bytes(&mut stack, 4, &(*(argument_pointer as *const u32)).to_le_bytes()),
            FFI_TYPE_DOUBLE | FFI_TYPE_LONGDOUBLE if next_vector < MAX_VECTOR_REGISTERS => {
                frame.vector[next_vector][0] = *(argument_pointer as *const u64);
                next_vector += 1;
            }
            FFI_TYPE_DOUBLE | FFI_TYPE_LONGDOUBLE => {
                push_stack_bytes(&mut stack, 8, &(*(argument_pointer as *const u64)).to_le_bytes())
            }
            FFI_TYPE_STRUCT | FFI_TYPE_COMPLEX => {
                if let Some(hfa) = classify_hfa(argument_type) {
                    match hfa {
                        HfaKind::Float(count) if next_vector + count <= MAX_VECTOR_REGISTERS => {
                            for slot in 0..count {
                                frame.vector[next_vector + slot][0] =
                                    (argument_pointer as *const u32).add(slot).read() as u64;
                            }
                            next_vector += count;
                        }
                        HfaKind::Double(count) if next_vector + count <= MAX_VECTOR_REGISTERS => {
                            for slot in 0..count {
                                frame.vector[next_vector + slot][0] = (argument_pointer as *const u64).add(slot).read();
                            }
                            next_vector += count;
                        }
                        _ => {
                            next_vector = MAX_VECTOR_REGISTERS;
                            let bytes = std::slice::from_raw_parts(argument_pointer as *const u8, size);
                            push_stack_bytes(&mut stack, align, bytes);
                        }
                    }
                } else if size <= 16 {
                    let needed = size.div_ceil(8);
                    if next_general + needed <= MAX_GENERAL_REGISTERS {
                        let mut raw = [0u8; 16];
                        ptr::copy_nonoverlapping(argument_pointer as *const u8, raw.as_mut_ptr(), size);
                        if needed >= 1 {
                            frame.general[next_general] = u64::from_le_bytes(raw[0..8].try_into().unwrap());
                        }
                        if needed >= 2 {
                            frame.general[next_general + 1] = u64::from_le_bytes(raw[8..16].try_into().unwrap());
                        }
                        next_general += needed;
                    } else {
                        next_general = MAX_GENERAL_REGISTERS;
                        let bytes = std::slice::from_raw_parts(argument_pointer as *const u8, size);
                        push_stack_bytes(&mut stack, align, bytes);
                    }
                } else {
                    let mut copy = vec![0u8; size];
                    ptr::copy_nonoverlapping(argument_pointer as *const u8, copy.as_mut_ptr(), size);
                    let address = copy.as_ptr() as usize as u64;
                    large_copies.push(copy);
                    if next_general < MAX_GENERAL_REGISTERS {
                        frame.general[next_general] = address;
                        next_general += 1;
                    } else {
                        push_stack_bytes(&mut stack, 8, &address.to_le_bytes());
                    }
                }
            }
            _ if next_general < MAX_GENERAL_REGISTERS => {
                frame.general[next_general] = read_extended_word(argument_type, argument_pointer);
                next_general += 1;
            }
            _ => {
                let bytes = std::slice::from_raw_parts(argument_pointer as *const u8, size.max(1));
                push_stack_bytes(&mut stack, align, bytes);
            }
        }
    }

    let aligned_stack = stack.len().next_multiple_of(16);
    stack.resize(aligned_stack, 0);
    let stack_pointer = if stack.is_empty() { ptr::null() } else { stack.as_ptr() };
    gamebridge_ffi_call_raw(&mut frame, function, stack.len(), stack_pointer);
    drop(large_copies);
    write_return_value(rtype, &frame, rvalue);
}

unsafe extern "C" fn ffi_get_struct_offsets(abi: u32, struct_type: *mut FfiType, offsets: *mut usize) -> i32 {
    if abi != FFI_SYSV {
        return FFI_BAD_ABI;
    }
    if struct_type.is_null() || (*struct_type).kind != FFI_TYPE_STRUCT || (*struct_type).elements.is_null() {
        return FFI_BAD_TYPEDEF;
    }
    let mut offset = 0usize;
    let mut max_align = 1usize;
    let mut index = 0usize;
    loop {
        let element = *(*struct_type).elements.add(index);
        if element.is_null() {
            break;
        }
        let (size, align) = match ensure_type_layout(element) {
            Ok(layout) => layout,
            Err(code) => return code,
        };
        offset = offset.next_multiple_of(align);
        if !offsets.is_null() {
            *offsets.add(index) = offset;
        }
        offset += size;
        max_align = max_align.max(align);
        index += 1;
    }
    (*struct_type).alignment = max_align as u16;
    (*struct_type).size = offset.next_multiple_of(max_align);
    FFI_OK
}

extern "C" fn ffi_get_default_abi() -> u32 {
    FFI_SYSV
}

extern "C" fn ffi_get_closure_size() -> usize {
    CLOSURE_MINIMUM_BYTES
}

/// Registers `libffi` functions and `ffi_type_*` globals for Apple ARM64.
pub fn register(registry: &mut Registry) {
    registry.function("ffi_prep_cif", ffi_prep_cif as usize);
    registry.function("ffi_prep_cif_var", ffi_prep_cif_var as usize);
    registry.function("ffi_call", ffi_call as usize);
    registry.function("ffi_get_struct_offsets", ffi_get_struct_offsets as usize);
    registry.function("ffi_get_default_abi", ffi_get_default_abi as usize);
    registry.function("ffi_get_closure_size", ffi_get_closure_size as usize);
    foreign_closures::register(registry);

    macro_rules! data_symbols {
        ($($name:literal => $global:ident),* $(,)?) => { $(registry.data($name, &raw const $global as usize);)* };
    }
    data_symbols!(
        "ffi_type_void" => FFI_TYPE_VOID_DATA, "ffi_type_uint8" => FFI_TYPE_UINT8_DATA,
        "ffi_type_sint8" => FFI_TYPE_SINT8_DATA, "ffi_type_uint16" => FFI_TYPE_UINT16_DATA,
        "ffi_type_sint16" => FFI_TYPE_SINT16_DATA, "ffi_type_uint32" => FFI_TYPE_UINT32_DATA,
        "ffi_type_sint32" => FFI_TYPE_SINT32_DATA, "ffi_type_uint64" => FFI_TYPE_UINT64_DATA,
        "ffi_type_sint64" => FFI_TYPE_SINT64_DATA, "ffi_type_float" => FFI_TYPE_FLOAT_DATA,
        "ffi_type_double" => FFI_TYPE_DOUBLE_DATA, "ffi_type_longdouble" => FFI_TYPE_LONGDOUBLE_DATA,
        "ffi_type_pointer" => FFI_TYPE_POINTER_DATA, "ffi_type_complex_float" => FFI_TYPE_COMPLEX_FLOAT_DATA,
        "ffi_type_complex_double" => FFI_TYPE_COMPLEX_DOUBLE_DATA,
        "ffi_type_complex_longdouble" => FFI_TYPE_COMPLEX_DOUBLE_DATA,
    );
}
