//! Per-thread variables (`__thread`, C++ `thread_local`) of every loaded file.
//!
//! Used by `super::load` (`set_up` after binding), `dlsym` (`address_of`), and the games'
//! code through `_tlv_bootstrap` and `_tlv_atexit`. Uses `super::{images, macho}`.
//!
//! Each variable has a descriptor of three words: a function, a key and an offset. The
//! game calls the function with the descriptor in x0 and gets the variable's address
//! back in x0, with every other register kept, as Apple's does. A thread's copy of a
//! file's variables is made on its first use.
//!
//! Main parts, in order: `Template`, `set_up`, the assembly entry point, the address
//! lookup, each thread's blocks, and `_tlv_atexit`.

use std::sync::{OnceLock, RwLock};

use super::images::Loaded;
use super::macho::{
    SECTION_THREAD_LOCAL_INITIALIZERS, SECTION_THREAD_LOCAL_REGULAR, SECTION_THREAD_LOCAL_VARIABLES,
    SECTION_THREAD_LOCAL_ZEROFILL, SECTION_TYPE_MASK,
};

const DESCRIPTOR_BYTES: usize = 24;
const SMALLEST_ALIGNMENT: usize = 16;

/// The starting contents of one file's per-thread variables.
#[derive(Clone)]
struct Template {
    address: usize,
    size: usize,
    alignment: usize,
    /// Functions to run on a thread's new copy.
    initializers: Vec<usize>,
}

static TEMPLATES: RwLock<Vec<Template>> = RwLock::new(Vec::new());

extern "C" {
    static __dso_handle: u8;
    fn __cxa_thread_atexit_impl(
        destructor: extern "C" fn(usize),
        object: usize,
        shared_object: *const u8,
    ) -> libc::c_int;
    fn gamebridge_thread_variable_entry();
}

std::arch::global_asm!(
    ".globl gamebridge_thread_variable_entry",
    ".p2align 2",
    "gamebridge_thread_variable_entry:",
    "stp x29, x30, [sp, #-16]!",
    "mov x29, sp",
    "sub sp, sp, #672",
    "stp x1, x2, [sp, #0]",
    "stp x3, x4, [sp, #16]",
    "stp x5, x6, [sp, #32]",
    "stp x7, x8, [sp, #48]",
    "stp x9, x10, [sp, #64]",
    "stp x11, x12, [sp, #80]",
    "stp x13, x14, [sp, #96]",
    "stp x15, x16, [sp, #112]",
    "stp x17, x18, [sp, #128]",
    "mrs x1, nzcv",
    "str x1, [sp, #144]",
    "stp q0, q1, [sp, #160]",
    "stp q2, q3, [sp, #192]",
    "stp q4, q5, [sp, #224]",
    "stp q6, q7, [sp, #256]",
    "stp q8, q9, [sp, #288]",
    "stp q10, q11, [sp, #320]",
    "stp q12, q13, [sp, #352]",
    "stp q14, q15, [sp, #384]",
    "stp q16, q17, [sp, #416]",
    "stp q18, q19, [sp, #448]",
    "stp q20, q21, [sp, #480]",
    "stp q22, q23, [sp, #512]",
    "stp q24, q25, [sp, #544]",
    "stp q26, q27, [sp, #576]",
    "stp q28, q29, [sp, #608]",
    "stp q30, q31, [sp, #640]",
    "bl gamebridge_thread_variable_address",
    "ldp q0, q1, [sp, #160]",
    "ldp q2, q3, [sp, #192]",
    "ldp q4, q5, [sp, #224]",
    "ldp q6, q7, [sp, #256]",
    "ldp q8, q9, [sp, #288]",
    "ldp q10, q11, [sp, #320]",
    "ldp q12, q13, [sp, #352]",
    "ldp q14, q15, [sp, #384]",
    "ldp q16, q17, [sp, #416]",
    "ldp q18, q19, [sp, #448]",
    "ldp q20, q21, [sp, #480]",
    "ldp q22, q23, [sp, #512]",
    "ldp q24, q25, [sp, #544]",
    "ldp q26, q27, [sp, #576]",
    "ldp q28, q29, [sp, #608]",
    "ldp q30, q31, [sp, #640]",
    "ldr x1, [sp, #144]",
    "msr nzcv, x1",
    "ldp x1, x2, [sp, #0]",
    "ldp x3, x4, [sp, #16]",
    "ldp x5, x6, [sp, #32]",
    "ldp x7, x8, [sp, #48]",
    "ldp x9, x10, [sp, #64]",
    "ldp x11, x12, [sp, #80]",
    "ldp x13, x14, [sp, #96]",
    "ldp x15, x16, [sp, #112]",
    "ldp x17, x18, [sp, #128]",
    "add sp, sp, #672",
    "ldp x29, x30, [sp], #16",
    "ret",
);

/// The address `_tlv_bootstrap` stands for.
pub fn entry_point() -> usize {
    gamebridge_thread_variable_entry as usize
}

/// Notes a file's starting values and points its descriptors at our function.
pub(super) fn set_up(loaded: &Loaded) {
    let sections = || loaded.image.segments.iter().flat_map(|segment| &segment.sections);
    let data = || {
        sections().filter(|section| {
            // An empty section's address is not checked against its segment.
            section.size != 0
                && matches!(
                    section.flags & SECTION_TYPE_MASK,
                    SECTION_THREAD_LOCAL_REGULAR | SECTION_THREAD_LOCAL_ZEROFILL
                )
        })
    };
    let has_variables = sections().any(|section| section.flags & SECTION_TYPE_MASK == SECTION_THREAD_LOCAL_VARIABLES);
    if !has_variables {
        return;
    }
    let first = data().map(|section| section.address).min().unwrap_or(0);
    let past = data()
        .map(|section| section.address + section.size)
        .max()
        .unwrap_or(first);
    let alignment = data()
        .map(|section| 1usize << section.alignment.min(14))
        .max()
        .unwrap_or(0)
        .max(SMALLEST_ALIGNMENT);
    let mut initializers = Vec::new();
    for section in sections().filter(|section| section.flags & SECTION_TYPE_MASK == SECTION_THREAD_LOCAL_INITIALIZERS) {
        let start = section.address.wrapping_add(loaded.slide) as usize;
        for index in 0..section.size as usize / 8 {
            initializers.push(unsafe { ((start + index * 8) as *const usize).read_unaligned() });
        }
    }
    let key = {
        let mut templates = TEMPLATES.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        templates.push(Template {
            address: first.wrapping_add(loaded.slide) as usize,
            size: (past - first) as usize,
            alignment,
            initializers,
        });
        templates.len() - 1
    };
    for section in sections().filter(|section| section.flags & SECTION_TYPE_MASK == SECTION_THREAD_LOCAL_VARIABLES) {
        let start = section.address.wrapping_add(loaded.slide) as usize;
        for index in 0..section.size as usize / DESCRIPTOR_BYTES {
            let descriptor = (start + index * DESCRIPTOR_BYTES) as *mut usize;
            unsafe {
                descriptor.write_unaligned(entry_point());
                descriptor.add(1).write_unaligned(key);
            }
        }
    }
}

/// This thread's address for the variable a descriptor names.
pub fn address_of(descriptor: usize) -> usize {
    gamebridge_thread_variable_address(descriptor as *const usize)
}

#[no_mangle]
extern "C" fn gamebridge_thread_variable_address(descriptor: *const usize) -> usize {
    let (key, offset) = unsafe { (descriptor.add(1).read_unaligned(), descriptor.add(2).read_unaligned()) };
    block(key) + offset
}

/// This thread's copy of file `key`'s variables, made if it has none.
fn block(key: usize) -> usize {
    let blocks = thread_blocks();
    if let Some(&block) = blocks.get(key) {
        if block != 0 {
            return block;
        }
    }
    let template = TEMPLATES.read().unwrap_or_else(|poisoned| poisoned.into_inner())[key].clone();
    let mut memory: *mut libc::c_void = std::ptr::null_mut();
    let result = unsafe { libc::posix_memalign(&mut memory, template.alignment, template.size.max(1)) };
    assert!(result == 0, "no memory for a thread's variables");
    unsafe { std::ptr::copy_nonoverlapping(template.address as *const u8, memory as *mut u8, template.size) };
    if blocks.len() <= key {
        blocks.resize(key + 1, 0);
    }
    blocks[key] = memory as usize;
    // Set first: the initializers use these variables.
    for &initializer in &template.initializers {
        let initialize: extern "C" fn() = unsafe { std::mem::transmute(initializer) };
        initialize();
    }
    memory as usize
}

/// The calling thread's blocks by key. The reference must not be held across game code
/// that may use another file's variables for the first time.
fn thread_blocks<'a>() -> &'a mut Vec<usize> {
    static KEY: OnceLock<libc::pthread_key_t> = OnceLock::new();
    let key = *KEY.get_or_init(|| {
        let mut key = 0;
        let result = unsafe { libc::pthread_key_create(&mut key, Some(free_thread_blocks)) };
        assert!(result == 0, "no key for threads' variables");
        key
    });
    let mut blocks = unsafe { libc::pthread_getspecific(key) } as *mut Vec<usize>;
    if blocks.is_null() {
        blocks = Box::into_raw(Box::new(Vec::new()));
        unsafe { libc::pthread_setspecific(key, blocks as *const libc::c_void) };
    }
    unsafe { &mut *blocks }
}

unsafe extern "C" fn free_thread_blocks(blocks: *mut libc::c_void) {
    for block in *Box::from_raw(blocks as *mut Vec<usize>) {
        libc::free(block as *mut libc::c_void);
    }
}

/// `_tlv_atexit`: runs `destructor(object)` when the thread ends, the last one first.
/// The host keeps that list, and runs it before the variables are freed.
pub extern "C" fn thread_variable_at_exit(destructor: usize, object: usize) {
    let destructor: extern "C" fn(usize) = unsafe { std::mem::transmute(destructor) };
    unsafe { __cxa_thread_atexit_impl(destructor, object, &__dso_handle) };
}
