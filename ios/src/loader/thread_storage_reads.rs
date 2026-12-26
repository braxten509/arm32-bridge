//! Lets game code read its thread's data keys without asking, as it can on an iPhone.
//!
//! Used by `super::load` for each new file. Uses `super::{images, keep_registers}`,
//! `crate::apple_system::near` (memory beside the program) and `threads::storage_table` (the tables).
//!
//! On an iPhone the register TPIDRRO_EL0 holds the address of the thread's keys, and Unity from about
//! 2021 on reads it instead of calling `pthread_getspecific`. Linux keeps that register at zero, so each
//! such instruction becomes a jump to a small stub of its own, which puts our table's address in the
//! same register, changes nothing else and jumps back.
//!
//! A jump reaches 128 MB, so the stubs lie right after the program, and right before it for the first
//! part of a very big one.
//!
//! Main parts, in order: the instructions, `redirect`, `Stubs` beside a program, and one stub's words.

use super::images::Loaded;
use super::keep_registers::entry_keeping_registers;
use super::load::clear_cache;
use crate::apple_system::near;
use crate::apple_system::threads::storage_table;

/// `mrs x0, tpidrro_el0`; the lowest five bits name the register.
const READ_TABLE_ADDRESS: u32 = 0xD53B_D060;
const REGISTER_BITS: u32 = 0x1F;
/// The register number that means "nowhere".
const NO_REGISTER: u32 = 31;
/// The section flag of code.
const PURE_INSTRUCTIONS: u32 = 0x8000_0000;
const WORD_BYTES: usize = 4;
const STUB_WORDS: usize = 16;
const STUB_BYTES: usize = STUB_WORDS * WORD_BYTES;
/// How far a jump reaches, to both sides.
const JUMP_REACH: usize = 128 << 20;
/// The largest page a phone uses; stubs start on one.
const PAGE_BYTES: usize = 16384;
/// How many pages further away are tried when the memory beside the program is taken.
const PLACE_TRIES: usize = 64;

extern "C" {
    fn gamebridge_thread_storage_entry();
}

entry_keeping_registers!("gamebridge_thread_storage_entry", "gamebridge_thread_storage_table");

/// Points every direct read of the keys in `file` at our tables. The file's memory must still be writable.
pub(super) fn redirect(file: &Loaded) {
    let places = reads_in(file);
    if places.is_empty() {
        return;
    }
    let room = (places.len() * STUB_BYTES).next_multiple_of(PAGE_BYTES);
    let farthest = room + (PLACE_TRIES + 1) * PAGE_BYTES;
    let (after, before): (Vec<usize>, Vec<usize>) = places
        .iter()
        .partition(|&&place| file.end + farthest - place < JUMP_REACH);
    let end = file.end.next_multiple_of(PAGE_BYTES);
    let start = (file.start / PAGE_BYTES * PAGE_BYTES).saturating_sub(room);
    let mut count = fill(&after, room, |step| end + step * PAGE_BYTES);
    count += fill(&before, room, |step| start.saturating_sub(step * PAGE_BYTES));
    crate::log!("{count} of {} direct reads of a thread's keys redirected", places.len());
    if count < places.len() {
        crate::log!("PROBLEM: {} reads of a thread's keys will fail", places.len() - count);
    }
}

/// The addresses of all such instructions in the file's code.
fn reads_in(file: &Loaded) -> Vec<usize> {
    let mut places = Vec::new();
    let sections = file.image.segments.iter().flat_map(|segment| &segment.sections);
    for section in sections.filter(|section| section.flags & PURE_INSTRUCTIONS != 0) {
        let from = section.address.wrapping_add(file.slide) as usize;
        let size = section.size as usize / WORD_BYTES * WORD_BYTES;
        if !from.is_multiple_of(WORD_BYTES) || from < file.start || from.saturating_add(size) > file.end {
            continue;
        }
        let words = unsafe { std::slice::from_raw_parts(from as *const u32, size / WORD_BYTES) };
        for (index, word) in words.iter().enumerate() {
            if word & !REGISTER_BITS == READ_TABLE_ADDRESS && word & REGISTER_BITS != NO_REGISTER {
                places.push(from + index * WORD_BYTES);
            }
        }
    }
    places
}

/// Makes a stub for each of `reads` in fresh memory at the first free of the places `place_of` gives,
/// and turns the reads it can reach into jumps. Gives how many.
fn fill(reads: &[usize], room: usize, place_of: impl Fn(usize) -> usize) -> usize {
    if reads.is_empty() {
        return 0;
    }
    let writable = libc::PROT_READ | libc::PROT_WRITE;
    let Some(stubs) = (0..PLACE_TRIES)
        .map(place_of)
        .find(|&place| near::map_exactly(place, room, writable))
    else {
        return 0;
    };
    let mut jumps = Vec::new();
    for (index, &read) in reads.iter().enumerate() {
        let stub = stubs + index * STUB_BYTES;
        let register = unsafe { (read as *const u32).read() } & REGISTER_BITS;
        if let (Some(there), Some(words)) = (jump(read, stub), stub_words(stub, read + WORD_BYTES, register)) {
            unsafe { (stub as *mut [u32; STUB_WORDS]).write(words) };
            jumps.push((read, there));
        }
    }
    clear_cache(stubs, stubs + room);
    // The game's code changes only once the stubs can run.
    if unsafe { libc::mprotect(stubs as *mut _, room, libc::PROT_READ | libc::PROT_EXEC) } != 0 {
        return 0;
    }
    for &(read, there) in &jumps {
        unsafe { (read as *mut u32).write(there) };
    }
    jumps.len()
}

/// `b`: a jump from one address to another, if it reaches.
fn jump(from: usize, to: usize) -> Option<u32> {
    let distance = to as i64 - from as i64;
    (distance.unsigned_abs() < JUMP_REACH as u64).then_some(0x1400_0000 | (distance >> 2) as u32 & 0x03FF_FFFF)
}

/// The stub at `stub`: puts the table's address in `register` and goes to `back`. On a thread that has no
/// table yet it calls our entry, below the 128 bytes under the stack that belong to the game's function.
fn stub_words(stub: usize, back: usize, register: u32) -> Option<[u32; STUB_WORDS]> {
    let distance = storage_table::slot_distance();
    let scaled = u32::try_from(distance / 8).ok()?;
    if !distance.is_multiple_of(8) || scaled >= 1 << 12 {
        return None;
    }
    let entry = gamebridge_thread_storage_entry as usize as u64;
    Some([
        0xD53B_D040 | register,                                // mrs xR, tpidr_el0
        0xF940_0000 | scaled << 10 | register << 5 | register, // ldr xR, [xR, #distance]
        0xB400_0040 | register,                                // cbz xR, two words on
        jump(stub + 3 * WORD_BYTES, back)?,
        0xD102_83FF,               // sub sp, sp, #160
        0xA900_7BE0,               // stp x0, x30, [sp]
        0x5800_0000 | 8 << 5 | 30, // ldr x30, the entry's address below
        0xD63F_03C0,               // blr x30
        0xF900_0BE0,               // str x0, [sp, #16]
        0xA940_7BE0,               // ldp x0, x30, [sp]
        0xF940_0BE0 | register,    // ldr xR, [sp, #16]
        0x9102_83FF,               // add sp, sp, #160
        jump(stub + 12 * WORD_BYTES, back)?,
        0xD503_201F, // nop
        entry as u32,
        (entry >> 32) as u32,
    ])
}
