//! A small stand-in for Apple's program loader file, `/usr/lib/dyld`, in memory.
//!
//! On an iPhone a file's start-up functions and `main` are called by dyld, so the return address
//! they see lies inside dyld's own file. Some libraries walk back from that address, one memory
//! page at a time, until they meet a file header; without one they run off our memory and crash.
//!
//! Used by `super::start_up` and `super::run` (`call`), and by `dladdr` and crash reports
//! (`contains`, `header`, `path_address`). Uses `super::symbols` for the path text.
//!
//! Everything here is written from the public file format. Nothing comes from Apple's dyld.
//!
//! Main parts, in order: the file format's numbers, the calling code, `call`, the questions about
//! the image, and the building of it.

use std::sync::OnceLock;

use super::load::clear_cache;
use super::symbols::leak_cstr;

pub(crate) const PATH: &str = "/usr/lib/dyld";
/// One iPhone memory page: the walk back goes in steps of this size.
const PAGE_BYTES: usize = 0x4000;
/// Where the code starts, past the header and its load commands.
const CODE_OFFSET: usize = 0x1000;

const FILE_MAGIC: u32 = 0xFEED_FACF;
const PROCESSOR_ARM64: u32 = 0x0100_000C;
const FILE_TYPE_LOADER: u32 = 7;
/// No undefined names, made for dyld, names looked up by library.
const HEADER_FLAGS: u32 = 0x85;
const COMMAND_SEGMENT: u32 = 0x19;
const COMMAND_LOADER_NAME: u32 = 0xF;
const COMMAND_IDENTIFIER: u32 = 0x1B;
const COMMAND_COUNT: u32 = 3;
const SEGMENT_COMMAND_BYTES: u32 = 72 + 80;
const LOADER_NAME_COMMAND_BYTES: u32 = 32;
const LOADER_NAME_OFFSET: u32 = 12;
const IDENTIFIER_COMMAND_BYTES: u32 = 24;
const READ_AND_RUN: u32 = 5;
const INSTRUCTIONS_ONLY: u32 = 0x8000_0400;
const CODE_ALIGNMENT_POWER: u32 = 2;
const NAME_BYTES: usize = 16;
/// Names this stand-in, as the identifier in a real file names its build.
const IDENTIFIER: &[u8; 16] = b"GameBridge-dyld1";

/// Calls the function in x0 with the arguments after it, keeping a normal stack frame.
const CALLING_CODE: [u32; 11] = [
    0xA9BF_7BFD, // stp x29, x30, [sp, #-16]!
    0x9100_03FD, // mov x29, sp
    0xAA00_03F0, // mov x16, x0
    0xAA01_03E0, // mov x0, x1
    0xAA02_03E1, // mov x1, x2
    0xAA03_03E2, // mov x2, x3
    0xAA04_03E3, // mov x3, x4
    0xAA05_03E4, // mov x4, x5
    0xD63F_0200, // blr x16
    0xA8C1_7BFD, // ldp x29, x30, [sp], #16
    0xD65F_03C0, // ret
];

/// Where the image starts, once made.
static IMAGE: OnceLock<usize> = OnceLock::new();

type Caller = extern "C" fn(usize, i32, usize, usize, usize, usize) -> i32;

/// Calls the game's `function` from inside the image, as dyld calls `main` and every start-up
/// function. A function that takes fewer arguments ignores the rest.
pub(super) fn call(
    function: usize,
    count: i32,
    values: usize,
    environment: usize,
    apple: usize,
    program_variables: usize,
) -> i32 {
    let caller: Caller = unsafe { std::mem::transmute(header() + CODE_OFFSET) };
    caller(function, count, values, environment, apple, program_variables)
}

/// Whether `address` lies in the image. Never makes it, so crash reports may ask.
pub(crate) fn contains(address: usize) -> bool {
    IMAGE
        .get()
        .is_some_and(|&start| (start..start + PAGE_BYTES).contains(&address))
}

/// The image's first byte, its file header.
pub(crate) fn header() -> usize {
    *IMAGE.get_or_init(build)
}

/// `PATH` as a C string kept for the run.
pub(crate) fn path_address() -> usize {
    static TEXT: OnceLock<usize> = OnceLock::new();
    *TEXT.get_or_init(|| leak_cstr(PATH))
}

/// Maps the page, writes the header and the code, and makes it runnable.
fn build() -> usize {
    let start = map_aligned_page();
    let code: Vec<u8> = CALLING_CODE.iter().flat_map(|word| word.to_le_bytes()).collect();
    let commands = header_bytes(start as u64, code.len() as u64);
    assert!(commands.len() <= CODE_OFFSET, "the header runs into the code");
    unsafe {
        std::ptr::copy_nonoverlapping(commands.as_ptr(), start as *mut u8, commands.len());
        std::ptr::copy_nonoverlapping(code.as_ptr(), (start + CODE_OFFSET) as *mut u8, code.len());
        clear_cache(start, start + PAGE_BYTES);
        let result = libc::mprotect(start as *mut _, PAGE_BYTES, libc::PROT_READ | libc::PROT_EXEC);
        assert!(result == 0, "can't make the program loader's code runnable");
    }
    start
}

/// A page that starts on an iPhone page boundary, also where the phone's own pages are smaller.
fn map_aligned_page() -> usize {
    let reserved = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            PAGE_BYTES * 2,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    assert!(reserved != libc::MAP_FAILED, "no memory for the program loader's image");
    (reserved as usize).next_multiple_of(PAGE_BYTES)
}

/// The file header and load commands of an image that stays where it was linked (`start`).
fn header_bytes(start: u64, code_bytes: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    let words = |bytes: &mut Vec<u8>, values: &[u32]| values.iter().for_each(|value| bytes.extend(value.to_le_bytes()));
    let longs = |bytes: &mut Vec<u8>, values: &[u64]| values.iter().for_each(|value| bytes.extend(value.to_le_bytes()));
    let name = |bytes: &mut Vec<u8>, text: &str| {
        let end = bytes.len() + NAME_BYTES;
        bytes.extend(text.as_bytes());
        bytes.resize(end, 0);
    };
    let command_bytes = SEGMENT_COMMAND_BYTES + LOADER_NAME_COMMAND_BYTES + IDENTIFIER_COMMAND_BYTES;
    words(
        &mut bytes,
        &[
            FILE_MAGIC,
            PROCESSOR_ARM64,
            0,
            FILE_TYPE_LOADER,
            COMMAND_COUNT,
            command_bytes,
            HEADER_FLAGS,
            0,
        ],
    );
    // The one segment, with its address, size, file offset and file size.
    words(&mut bytes, &[COMMAND_SEGMENT, SEGMENT_COMMAND_BYTES]);
    name(&mut bytes, "__TEXT");
    longs(&mut bytes, &[start, PAGE_BYTES as u64, 0, PAGE_BYTES as u64]);
    words(&mut bytes, &[READ_AND_RUN, READ_AND_RUN, 1, 0]);
    name(&mut bytes, "__text");
    name(&mut bytes, "__TEXT");
    longs(&mut bytes, &[start + CODE_OFFSET as u64, code_bytes]);
    words(
        &mut bytes,
        &[
            CODE_OFFSET as u32,
            CODE_ALIGNMENT_POWER,
            0,
            0,
            INSTRUCTIONS_ONLY,
            0,
            0,
            0,
        ],
    );
    let name_end = bytes.len() + LOADER_NAME_COMMAND_BYTES as usize;
    words(
        &mut bytes,
        &[COMMAND_LOADER_NAME, LOADER_NAME_COMMAND_BYTES, LOADER_NAME_OFFSET],
    );
    bytes.extend(PATH.as_bytes());
    bytes.resize(name_end, 0);
    words(&mut bytes, &[COMMAND_IDENTIFIER, IDENTIFIER_COMMAND_BYTES]);
    bytes.extend(IDENTIFIER);
    bytes
}
