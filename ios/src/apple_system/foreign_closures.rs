//! Apple ARM64 `libffi` closure allocation, shared dual-page trampoline pool, and callback dispatch.
//!
//! Used by `super::foreign_calls` to implement `ffi_closure_alloc`, `ffi_prep_closure_loc`,
//! `ffi_prep_closure`, and `ffi_closure_free` with W^X executable stubs on ARM64 Linux and Android.
//! Uses `super::foreign_calls` (ABI types and HFA classification), `super::heap`,
//! and `crate::loader::load::clear_cache`.
//!
//! Mirrors `apple_objects::reflect::block_implementations` and Apple's own `libffi`: stubs live in
//! shared pairs of pages where the code page is written once and flipped to `PROT_READ | PROT_EXEC`
//! forever, and each 16-byte stub reads its `ClosureContext*` and trampoline address from the
//! paired writable data page right behind it.
//!
//! Main parts, in order: ARM64 closure trampoline assembly, dual-page trampoline pool,
//! `ffi_closure_*` entry points, and `gamebridge_ffi_closure_dispatch`.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::foreign_calls::{
    classify_hfa, load_closure_return, CallFrame, FfiCif, HfaKind, CIF_FLAG_VARIADIC, CLOSURE_MINIMUM_BYTES,
    FFI_BAD_ABI, FFI_BAD_TYPEDEF, FFI_OK, FFI_SYSV, FFI_TYPE_COMPLEX, FFI_TYPE_DOUBLE, FFI_TYPE_FLOAT,
    FFI_TYPE_LONGDOUBLE, FFI_TYPE_STRUCT, MAX_GENERAL_REGISTERS, MAX_VECTOR_REGISTERS,
};
use crate::apple_system::heap;
use crate::loader::load::clear_cache;
use crate::loader::symbols::Registry;

type ClosureCallback = unsafe extern "C" fn(*mut FfiCif, *mut c_void, *mut *mut c_void, *mut c_void);

const STUB_BYTES: usize = 16;
const INSTRUCTION_BYTES: usize = 4;
const LOAD_OFFSET_SHIFT: u32 = 5;
/// `ldr x16, <pc + offset>` (loads `ClosureContext*` from data page slot `+0`).
const LOAD_CONTEXT_X16: u32 = 0x5800_0010;
/// `ldr x17, <pc + offset>` (loads trampoline address from data page slot `+8`).
const LOAD_TRAMPOLINE_X17: u32 = 0x5800_0011;
/// `br x17`.
const BRANCH_X17: u32 = 0xD61F_0220;
/// `nop`.
const NO_OPERATION: u32 = 0xD503_201F;
/// Offset of the trampoline pointer inside each 16-byte data-page slot.
const TRAMPOLINE_SLOT_OFFSET: usize = 8;

#[repr(C)]
struct ClosureContext {
    cif: *mut FfiCif,
    callback: Option<ClosureCallback>,
    user_data: *mut c_void,
}

struct ClosureEntry {
    stub: usize,
    context: usize,
}

struct ClosurePool {
    free: Vec<usize>,
    entries: HashMap<usize, ClosureEntry>,
    page_bytes: usize,
}

static POOL: Mutex<Option<ClosurePool>> = Mutex::new(None);

std::arch::global_asm!(
    // Entered from a shared RX pool stub with x16 = *const ClosureContext.
    ".globl gamebridge_ffi_closure_trampoline",
    ".p2align 2",
    "gamebridge_ffi_closure_trampoline:",
    "stp x29, x30, [sp, #-224]!",
    "mov x29, sp",
    "stp x0, x1, [sp, #16]",
    "stp x2, x3, [sp, #32]",
    "stp x4, x5, [sp, #48]",
    "stp x6, x7, [sp, #64]",
    "stp q0, q1, [sp, #80]",
    "stp q2, q3, [sp, #112]",
    "stp q4, q5, [sp, #144]",
    "stp q6, q7, [sp, #176]",
    "str x8, [sp, #208]",
    "mov x0, x16",
    "add x1, sp, #16",
    "add x2, sp, #224",
    "bl gamebridge_ffi_closure_dispatch",
    "ldp x0, x1, [sp, #16]",
    "ldp q0, q1, [sp, #80]",
    "ldp q2, q3, [sp, #112]",
    "ldp x29, x30, [sp], #224",
    "ret",
);

extern "C" {
    fn gamebridge_ffi_closure_trampoline();
}

fn lock_pool() -> MutexGuard<'static, Option<ClosurePool>> {
    POOL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl ClosurePool {
    fn new() -> Self {
        Self {
            free: Vec::new(),
            entries: HashMap::new(),
            page_bytes: 0,
        }
    }

    fn context_slot(&self, stub: usize) -> *const AtomicUsize {
        (stub + self.page_bytes) as *const AtomicUsize
    }

    /// Maps a code+data page pair, writes fixed stubs once, and permanently marks the code page RX.
    fn add_page_pair(&mut self) {
        let page_bytes = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        if page_bytes < STUB_BYTES {
            return;
        }
        let pages = unsafe {
            libc::mmap(
                ptr::null_mut(),
                page_bytes * 2,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if pages == libc::MAP_FAILED {
            return;
        }
        let start = pages as usize;
        let load_context = LOAD_CONTEXT_X16 | (((page_bytes / INSTRUCTION_BYTES) as u32) << LOAD_OFFSET_SHIFT);
        // Second instruction sits at `stub + 4`; data slot `+8` is `page_bytes + 4` bytes ahead.
        let trampoline_distance = page_bytes + TRAMPOLINE_SLOT_OFFSET - INSTRUCTION_BYTES;
        let load_trampoline =
            LOAD_TRAMPOLINE_X17 | (((trampoline_distance / INSTRUCTION_BYTES) as u32) << LOAD_OFFSET_SHIFT);
        let trampoline_address = gamebridge_ffi_closure_trampoline as usize;
        for stub in (start..start + page_bytes).step_by(STUB_BYTES) {
            unsafe {
                *(stub as *mut [u32; 4]) = [load_context, load_trampoline, BRANCH_X17, NO_OPERATION];
                *((stub + page_bytes) as *mut usize) = 0;
                *((stub + page_bytes + TRAMPOLINE_SLOT_OFFSET) as *mut usize) = trampoline_address;
            }
        }
        if unsafe { libc::mprotect(pages, page_bytes, libc::PROT_READ | libc::PROT_EXEC) } != 0 {
            unsafe { libc::munmap(pages, page_bytes * 2) };
            return;
        }
        clear_cache(start, start + page_bytes);
        self.page_bytes = page_bytes;
        self.free.extend((start..start + page_bytes).step_by(STUB_BYTES).rev());
    }
}

unsafe extern "C" fn ffi_closure_alloc(size: usize, code: *mut *mut c_void) -> *mut c_void {
    let writable = heap::malloc(size.max(CLOSURE_MINIMUM_BYTES));
    if writable.is_null() {
        return ptr::null_mut();
    }
    ptr::write_bytes(writable as *mut u8, 0, size.max(CLOSURE_MINIMUM_BYTES));
    let context = Box::into_raw(Box::new(ClosureContext {
        cif: ptr::null_mut(),
        callback: None,
        user_data: ptr::null_mut(),
    }));
    let mut guard = lock_pool();
    let pool = guard.get_or_insert_with(ClosurePool::new);
    if pool.free.is_empty() {
        pool.add_page_pair();
    }
    let Some(stub) = pool.free.pop() else {
        drop(guard);
        drop(Box::from_raw(context));
        heap::free(writable);
        return ptr::null_mut();
    };
    (*pool.context_slot(stub)).store(context as usize, Ordering::Release);
    pool.entries.insert(
        writable as usize,
        ClosureEntry {
            stub,
            context: context as usize,
        },
    );
    drop(guard);
    if !code.is_null() {
        *code = stub as *mut c_void;
    }
    writable
}

unsafe extern "C" fn ffi_prep_closure_loc(
    closure: *mut c_void,
    cif: *mut FfiCif,
    callback: Option<ClosureCallback>,
    user_data: *mut c_void,
    _codeloc: *mut c_void,
) -> i32 {
    if closure.is_null() || cif.is_null() || (*cif).abi != FFI_SYSV {
        return FFI_BAD_ABI;
    }
    let guard = lock_pool();
    let Some(entry) = guard.as_ref().and_then(|pool| pool.entries.get(&(closure as usize))) else {
        return FFI_BAD_TYPEDEF;
    };
    let context = entry.context as *mut ClosureContext;
    (*context).cif = cif;
    (*context).callback = callback;
    (*context).user_data = user_data;
    FFI_OK
}

unsafe extern "C" fn ffi_prep_closure(
    closure: *mut c_void,
    cif: *mut FfiCif,
    callback: Option<ClosureCallback>,
    user_data: *mut c_void,
) -> i32 {
    ffi_prep_closure_loc(closure, cif, callback, user_data, closure)
}

unsafe extern "C" fn ffi_closure_free(closure: *mut c_void) {
    if closure.is_null() {
        return;
    }
    let removed = {
        let mut guard = lock_pool();
        guard.as_mut().and_then(|pool| {
            let entry = pool.entries.remove(&(closure as usize))?;
            (*pool.context_slot(entry.stub)).store(0, Ordering::Release);
            pool.free.push(entry.stub);
            Some(entry)
        })
    };
    if let Some(entry) = removed {
        drop(Box::from_raw(entry.context as *mut ClosureContext));
    }
    heap::free(closure);
}

#[no_mangle]
unsafe extern "C" fn gamebridge_ffi_closure_dispatch(
    context: *const ClosureContext,
    frame: *mut CallFrame,
    caller_stack: *const u8,
) {
    if context.is_null() {
        return;
    }
    let Some(callback) = (*context).callback else {
        return;
    };
    let cif = (*context).cif;
    if cif.is_null() {
        return;
    }
    let nargs = (*cif).nargs as usize;
    let nfixed = if (*cif).flags & CIF_FLAG_VARIADIC != 0 {
        ((*cif).aarch64_nfixedargs as usize).min(nargs)
    } else {
        nargs
    };
    let mut next_general = 0usize;
    let mut next_vector = 0usize;
    let mut stack_offset = 0usize;
    let mut values: Vec<*mut c_void> = Vec::with_capacity(nargs);
    let mut staging: Vec<Vec<u8>> = Vec::new();

    for index in 0..nargs {
        let argument_type = *(*cif).arg_types.add(index);
        let kind = (*argument_type).kind;
        let size = (*argument_type).size;
        let align = ((*argument_type).alignment as usize).max(1);
        let is_variadic = index >= nfixed;

        if is_variadic {
            if matches!(kind, FFI_TYPE_STRUCT | FFI_TYPE_COMPLEX) && classify_hfa(argument_type).is_none() && size > 16
            {
                stack_offset = stack_offset.next_multiple_of(8);
                let slot = caller_stack.add(stack_offset) as *mut c_void;
                values.push(*(slot as *const *mut c_void));
                stack_offset += 8;
            } else {
                let slot_align = align.max(8);
                stack_offset = stack_offset.next_multiple_of(slot_align);
                let slot = caller_stack.add(stack_offset) as *mut c_void;
                values.push(slot);
                stack_offset += size.max(8).next_multiple_of(8);
            }
            continue;
        }

        match kind {
            FFI_TYPE_FLOAT => {
                if next_vector < MAX_VECTOR_REGISTERS {
                    values.push(ptr::addr_of_mut!((*frame).vector[next_vector][0]) as *mut c_void);
                    next_vector += 1;
                } else {
                    stack_offset = stack_offset.next_multiple_of(4);
                    values.push(caller_stack.add(stack_offset) as *mut c_void);
                    stack_offset += 4;
                }
            }
            FFI_TYPE_DOUBLE | FFI_TYPE_LONGDOUBLE => {
                if next_vector < MAX_VECTOR_REGISTERS {
                    values.push(ptr::addr_of_mut!((*frame).vector[next_vector][0]) as *mut c_void);
                    next_vector += 1;
                } else {
                    stack_offset = stack_offset.next_multiple_of(8);
                    values.push(caller_stack.add(stack_offset) as *mut c_void);
                    stack_offset += 8;
                }
            }
            FFI_TYPE_STRUCT | FFI_TYPE_COMPLEX => {
                if let Some(hfa) = classify_hfa(argument_type) {
                    match hfa {
                        HfaKind::Float(count) if next_vector + count <= MAX_VECTOR_REGISTERS => {
                            let mut staging_bytes = vec![0u8; count * 4];
                            for slot in 0..count {
                                let bits = ((*frame).vector[next_vector + slot][0] as u32).to_le_bytes();
                                staging_bytes[slot * 4..slot * 4 + 4].copy_from_slice(&bits);
                            }
                            next_vector += count;
                            values.push(staging_bytes.as_mut_ptr() as *mut c_void);
                            staging.push(staging_bytes);
                        }
                        HfaKind::Double(count) if next_vector + count <= MAX_VECTOR_REGISTERS => {
                            let mut staging_bytes = vec![0u8; count * 8];
                            for slot in 0..count {
                                let bits = (*frame).vector[next_vector + slot][0].to_le_bytes();
                                staging_bytes[slot * 8..slot * 8 + 8].copy_from_slice(&bits);
                            }
                            next_vector += count;
                            values.push(staging_bytes.as_mut_ptr() as *mut c_void);
                            staging.push(staging_bytes);
                        }
                        _ => {
                            next_vector = MAX_VECTOR_REGISTERS;
                            stack_offset = stack_offset.next_multiple_of(align);
                            values.push(caller_stack.add(stack_offset) as *mut c_void);
                            stack_offset += size;
                        }
                    }
                } else if size <= 16 {
                    let needed = size.div_ceil(8);
                    if next_general + needed <= MAX_GENERAL_REGISTERS {
                        values.push(ptr::addr_of_mut!((*frame).general[next_general]) as *mut c_void);
                        next_general += needed;
                    } else {
                        next_general = MAX_GENERAL_REGISTERS;
                        stack_offset = stack_offset.next_multiple_of(align);
                        values.push(caller_stack.add(stack_offset) as *mut c_void);
                        stack_offset += size;
                    }
                } else if next_general < MAX_GENERAL_REGISTERS {
                    values.push((*frame).general[next_general] as usize as *mut c_void);
                    next_general += 1;
                } else {
                    stack_offset = stack_offset.next_multiple_of(8);
                    values.push(*(caller_stack.add(stack_offset) as *const *mut c_void));
                    stack_offset += 8;
                }
            }
            _ => {
                if next_general < MAX_GENERAL_REGISTERS {
                    values.push(ptr::addr_of_mut!((*frame).general[next_general]) as *mut c_void);
                    next_general += 1;
                } else {
                    stack_offset = stack_offset.next_multiple_of(align);
                    values.push(caller_stack.add(stack_offset) as *mut c_void);
                    stack_offset += size.max(1);
                }
            }
        }
    }

    let rtype = (*cif).rtype;
    let indirect_struct = !rtype.is_null()
        && matches!((*rtype).kind, FFI_TYPE_STRUCT | FFI_TYPE_COMPLEX)
        && classify_hfa(rtype).is_none()
        && (*rtype).size > 16;
    let mut return_storage = [0u64; 4];
    let rvalue = if indirect_struct {
        (*frame).indirect_return as usize as *mut c_void
    } else {
        return_storage.as_mut_ptr() as *mut c_void
    };
    let argument_values = if values.is_empty() {
        ptr::null_mut()
    } else {
        values.as_mut_ptr()
    };
    callback(cif, rvalue, argument_values, (*context).user_data);
    drop(staging);
    if !indirect_struct {
        load_closure_return(rtype, rvalue, &mut *frame);
    }
}

/// Registers `ffi_closure_alloc`, `ffi_closure_free`, `ffi_prep_closure_loc`, and `ffi_prep_closure`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("ffi_closure_alloc", ffi_closure_alloc as usize);
    registry.function("ffi_closure_free", ffi_closure_free as usize);
    registry.function("ffi_prep_closure_loc", ffi_prep_closure_loc as usize);
    registry.function("ffi_prep_closure", ffi_prep_closure as usize);
}
