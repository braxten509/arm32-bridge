//! ARM64 register layout helpers: Linux `ucontext_t` conversion, Darwin Mach state encoding, and self-capture.
//!
//! Used by `crate::apple_system::suspend` and `super::exception_delivery`. Uses `libc` and
//! inline ARM64 assembly (`global_asm!`) to snapshot the calling thread's live registers.
//!
//! Linux `aarch64` `struct sigcontext` places `__reserved[4096]` at byte offset 288 (16-byte
//! aligned) holding `fpsimd_context` and `esr_context` records on both glibc and Android Bionic.
//!
//! Main parts, in order: Mach flavor and Linux context constants, assembly self-capture,
//! `ThreadRegisters`, context read/write functions, and Darwin state encoders/decoders.

pub(crate) const ARM_THREAD_STATE: i32 = 1;
pub(crate) const ARM_THREAD_STATE64: i32 = 6;
/// x0-x28, fp, lr, sp, pc, then cpsr and padding (in 32-bit words).
pub(crate) const ARM_THREAD_STATE64_COUNT: u32 = 68;
pub(crate) const ARM_EXCEPTION_STATE64: i32 = 7;
/// far (64-bit), esr (32-bit), exception (32-bit), in 32-bit words.
pub(crate) const ARM_EXCEPTION_STATE64_COUNT: u32 = 4;
pub(crate) const THREAD_STATE_NONE: i32 = 13;
pub(crate) const ARM_NEON_STATE64: i32 = 17;
/// v0-v31 (128-bit each), fpsr, fpcr, in 32-bit words.
pub(crate) const ARM_NEON_STATE64_COUNT: u32 = 130;

pub(crate) const GENERAL_REGISTER_COUNT: usize = 34;
pub(crate) const NEON_WORD_COUNT: usize = 64;

/// The condition flags, the only part of `cpsr` a program may change.
const CONDITION_FLAGS: u64 = 0xF000_0000;
/// Byte offset of `__reserved[4096]` inside Linux `aarch64` `struct sigcontext`.
const MCONTEXT_RESERVED_OFFSET: usize = 288;
const MCONTEXT_RESERVED_BYTES: usize = 4096;
const CONTEXT_HEADER_BYTES: usize = 8;
const FPSIMD_MAGIC: u32 = 0x4650_8001;
const ESR_MAGIC: u32 = 0x4553_5201;

std::arch::global_asm!(
    ".globl gamebridge_capture_self_general",
    ".p2align 2",
    "gamebridge_capture_self_general:",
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
    "mov x9, sp",
    "stp x30, x9, [x0, #240]",
    "mrs x10, nzcv",
    "stp x30, x10, [x0, #256]",
    "ret",
    ".globl gamebridge_capture_self_neon",
    ".p2align 2",
    "gamebridge_capture_self_neon:",
    "stp q0, q1, [x0, #0]",
    "stp q2, q3, [x0, #32]",
    "stp q4, q5, [x0, #64]",
    "stp q6, q7, [x0, #96]",
    "stp q8, q9, [x0, #128]",
    "stp q10, q11, [x0, #160]",
    "stp q12, q13, [x0, #192]",
    "stp q14, q15, [x0, #224]",
    "stp q16, q17, [x0, #256]",
    "stp q18, q19, [x0, #288]",
    "stp q20, q21, [x0, #320]",
    "stp q22, q23, [x0, #352]",
    "stp q24, q25, [x0, #384]",
    "stp q26, q27, [x0, #416]",
    "stp q28, q29, [x0, #448]",
    "stp q30, q31, [x0, #480]",
    "mrs x9, fpsr",
    "mrs x10, fpcr",
    "str w9, [x0, #512]",
    "str w10, [x0, #516]",
    "ret",
);

extern "C" {
    fn gamebridge_capture_self_general(out: *mut u64);
    fn gamebridge_capture_self_neon(out: *mut u8);
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Aarch64ContextHeader {
    magic: u32,
    size: u32,
}

#[repr(C)]
struct FpsimdContext {
    head: Aarch64ContextHeader,
    fpsr: u32,
    fpcr: u32,
    vregs: [u128; 32],
}

#[repr(C)]
struct EsrContext {
    head: Aarch64ContextHeader,
    esr: u64,
}

/// Snapshot of a thread's ARM64 general, NEON, and exception registers.
pub(crate) struct ThreadRegisters {
    pub general: [u64; GENERAL_REGISTER_COUNT],
    pub neon_words: [u64; NEON_WORD_COUNT],
    pub fpsr: u32,
    pub fpcr: u32,
    pub fault_address: u64,
    pub syndrome: u32,
}

/// Captures the calling thread's live ARM64 general registers.
pub(crate) fn capture_self_general() -> [u64; GENERAL_REGISTER_COUNT] {
    let mut general = [0u64; GENERAL_REGISTER_COUNT];
    unsafe { gamebridge_capture_self_general(general.as_mut_ptr()) };
    general
}

/// Captures the calling thread's live ARM64 NEON registers in Darwin layout (`arm_neon_state64_t`).
pub(crate) fn capture_self_neon_bytes() -> [u8; ARM_NEON_STATE64_COUNT as usize * 4] {
    let mut bytes = [0u8; ARM_NEON_STATE64_COUNT as usize * 4];
    unsafe { gamebridge_capture_self_neon(bytes.as_mut_ptr()) };
    bytes
}

/// Reads general, NEON, and exception registers from a Linux `aarch64` `ucontext_t`.
pub(crate) unsafe fn read_context_registers(context: *const libc::ucontext_t) -> ThreadRegisters {
    let machine = &(*context).uc_mcontext;
    let mut general = [0u64; GENERAL_REGISTER_COUNT];
    for (index, value) in machine
        .regs
        .iter()
        .chain([&machine.sp, &machine.pc, &machine.pstate])
        .enumerate()
    {
        general[index] = *value;
    }
    let mut neon_words = [0u64; NEON_WORD_COUNT];
    let mut fpsr = 0u32;
    let mut fpcr = 0u32;
    let mut syndrome = 0u32;
    let base = (machine as *const libc::mcontext_t as *const u8).add(MCONTEXT_RESERVED_OFFSET);
    if let Some(fpsimd_pointer) = find_context_record(base, FPSIMD_MAGIC, std::mem::size_of::<FpsimdContext>()) {
        let fpsimd = &*(fpsimd_pointer as *const FpsimdContext);
        fpsr = fpsimd.fpsr;
        fpcr = fpsimd.fpcr;
        for (index, &lane) in fpsimd.vregs.iter().enumerate() {
            neon_words[index * 2] = lane as u64;
            neon_words[index * 2 + 1] = (lane >> 64) as u64;
        }
    }
    if let Some(esr_pointer) = find_context_record(base, ESR_MAGIC, std::mem::size_of::<EsrContext>()) {
        let esr = &*(esr_pointer as *const EsrContext);
        syndrome = esr.esr as u32;
    }
    ThreadRegisters {
        general,
        neon_words,
        fpsr,
        fpcr,
        fault_address: machine.fault_address,
        syndrome,
    }
}

/// Writes general registers (`x0..x30`, `sp`, `pc`, and condition flags) into `ucontext_t`.
pub(crate) unsafe fn write_general_to_context(general: &[u64; GENERAL_REGISTER_COUNT], context: *mut libc::ucontext_t) {
    let machine = &mut (*context).uc_mcontext;
    for (index, register) in machine.regs.iter_mut().enumerate() {
        *register = general[index];
    }
    machine.sp = general[31];
    machine.pc = general[32];
    machine.pstate = (machine.pstate & !CONDITION_FLAGS) | (general[33] & CONDITION_FLAGS);
}

/// Writes NEON registers (`v0..v31`, `fpsr`, `fpcr`) into `ucontext_t`'s `fpsimd_context`.
pub(crate) unsafe fn write_neon_to_context(
    neon_words: &[u64; NEON_WORD_COUNT],
    fpsr: u32,
    fpcr: u32,
    context: *mut libc::ucontext_t,
) {
    let base = (&mut (*context).uc_mcontext as *mut libc::mcontext_t as *mut u8).add(MCONTEXT_RESERVED_OFFSET);
    if let Some(fpsimd_pointer) = find_context_record_mut(base, FPSIMD_MAGIC, std::mem::size_of::<FpsimdContext>()) {
        let fpsimd = &mut *(fpsimd_pointer as *mut FpsimdContext);
        fpsimd.fpsr = fpsr;
        fpsimd.fpcr = fpcr;
        for (index, lane) in fpsimd.vregs.iter_mut().enumerate() {
            *lane = u128::from(neon_words[index * 2]) | (u128::from(neon_words[index * 2 + 1]) << 64);
        }
    }
}

/// Encodes `[u64; 34]` into Darwin's 68-word `arm_thread_state64_t`.
pub(crate) fn encode_general_state(general: &[u64; GENERAL_REGISTER_COUNT], out: &mut [u32]) {
    for (index, &value) in general.iter().take(33).enumerate() {
        out[index * 2] = value as u32;
        out[index * 2 + 1] = (value >> 32) as u32;
    }
    out[66] = general[33] as u32;
    out[67] = 0;
}

/// Decodes Darwin's 68-word `arm_thread_state64_t` into `[u64; 34]`.
pub(crate) fn decode_general_state(words: &[u32]) -> [u64; GENERAL_REGISTER_COUNT] {
    let mut general = [0u64; GENERAL_REGISTER_COUNT];
    for (index, target) in general.iter_mut().take(33).enumerate() {
        *target = u64::from(words[index * 2]) | (u64::from(words[index * 2 + 1]) << 32);
    }
    general[33] = u64::from(words[66]);
    general
}

/// Encodes NEON lanes and status registers into Darwin's 130-word `arm_neon_state64_t`.
pub(crate) fn encode_neon_state(neon_words: &[u64; NEON_WORD_COUNT], fpsr: u32, fpcr: u32, out: &mut [u32]) {
    for (index, &value) in neon_words.iter().enumerate() {
        out[index * 2] = value as u32;
        out[index * 2 + 1] = (value >> 32) as u32;
    }
    out[128] = fpsr;
    out[129] = fpcr;
}

/// Decodes Darwin's 130-word `arm_neon_state64_t` into 64-bit lane halves, `fpsr`, and `fpcr`.
pub(crate) fn decode_neon_state(words: &[u32]) -> ([u64; NEON_WORD_COUNT], u32, u32) {
    let mut neon_words = [0u64; NEON_WORD_COUNT];
    for (index, target) in neon_words.iter_mut().enumerate() {
        *target = u64::from(words[index * 2]) | (u64::from(words[index * 2 + 1]) << 32);
    }
    (neon_words, words[128], words[129])
}

/// Encodes fault address and syndrome into Darwin's 4-word `arm_exception_state64_t`.
pub(crate) fn encode_exception_state(fault_address: u64, syndrome: u32, out: &mut [u32]) {
    out[0] = fault_address as u32;
    out[1] = (fault_address >> 32) as u32;
    out[2] = syndrome;
    out[3] = 0;
}

unsafe fn find_context_record(base: *const u8, magic: u32, minimum_size: usize) -> Option<*const u8> {
    let mut offset = 0usize;
    while offset + CONTEXT_HEADER_BYTES <= MCONTEXT_RESERVED_BYTES {
        let header = (base.add(offset) as *const Aarch64ContextHeader).read_unaligned();
        if header.magic == 0 || (header.size as usize) < CONTEXT_HEADER_BYTES {
            break;
        }
        let record_size = header.size as usize;
        if offset + record_size > MCONTEXT_RESERVED_BYTES {
            break;
        }
        if header.magic == magic && record_size >= minimum_size {
            return Some(base.add(offset));
        }
        offset += record_size;
    }
    None
}

unsafe fn find_context_record_mut(base: *mut u8, magic: u32, minimum_size: usize) -> Option<*mut u8> {
    find_context_record(base as *const u8, magic, minimum_size).map(|pointer| pointer as *mut u8)
}
