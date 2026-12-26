//! `libbz2`'s reading calls: decompressing a bzip2 file opened with `fopen`, or a block of memory.
//!
//! Used by `crate::apple::register`. Android has no public `libbz2`, so the decompressor is our
//! own. A game's `FILE *` is the host's own. Uses `crate::loader::symbols`, and `decoder`,
//! `huffman` and `random_table` beside this file.
//!
//! Main parts, in order: the library's numbers, `register`, `BZ2_bzReadOpen`, `BZ2_bzRead`,
//! `BZ2_bzReadClose`, `BZ2_bzBuffToBuffDecompress`, and the decoder's two sources.

mod decoder;
mod huffman;
mod random_table;

use crate::loader::symbols::Registry;
use decoder::{Decoder, Source};

const BZ_OK: i32 = 0;
const BZ_STREAM_END: i32 = 4;
const BZ_SEQUENCE_ERROR: i32 = -1;
const BZ_PARAM_ERROR: i32 = -2;
const BZ_DATA_ERROR: i32 = -4;
const BZ_DATA_ERROR_MAGIC: i32 = -5;
const BZ_IO_ERROR: i32 = -6;
const BZ_UNEXPECTED_EOF: i32 = -7;
const BZ_OUTBUFF_FULL: i32 = -8;
/// The most bytes a caller may hand back to `BZ2_bzReadOpen`, and the size read from the file.
const BZ_MAX_UNUSED: usize = 5000;
const LARGEST_VERBOSITY: i32 = 4;

/// The `BZFILE` a game holds; it never looks inside.
struct Reader {
    decoder: Decoder<HostFile>,
}

struct HostFile(*mut libc::FILE);

/// Registers the three reading calls and the one for a whole block of memory.
pub fn register(registry: &mut Registry) {
    registry.function("BZ2_bzReadOpen", bz_read_open as usize);
    registry.function("BZ2_bzRead", bz_read as usize);
    registry.function("BZ2_bzReadClose", bz_read_close as usize);
    registry.function("BZ2_bzBuffToBuffDecompress", decompress_memory as usize);
}

unsafe fn report(error: *mut i32, code: i32) {
    if !error.is_null() {
        *error = code;
    }
}

unsafe extern "C" fn bz_read_open(
    error: *mut i32,
    file: *mut libc::FILE,
    verbosity: i32,
    small: i32,
    unused: *const u8,
    unused_count: i32,
) -> *mut Reader {
    let unused_fits = if unused.is_null() {
        unused_count == 0
    } else {
        (0..=BZ_MAX_UNUSED as i32).contains(&unused_count)
    };
    if file.is_null() || !(0..=1).contains(&small) || !(0..=LARGEST_VERBOSITY).contains(&verbosity) || !unused_fits {
        report(error, BZ_PARAM_ERROR);
        return std::ptr::null_mut();
    }
    if libc::ferror(file) != 0 {
        report(error, BZ_IO_ERROR);
        return std::ptr::null_mut();
    }
    let unused = if unused_count == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(unused, unused_count as usize)
    };
    report(error, BZ_OK);
    Box::into_raw(Box::new(Reader {
        decoder: Decoder::new(HostFile(file), unused),
    }))
}

/// Gives the bytes read; 0 with an error code on a fault, `BZ_STREAM_END` with the last bytes.
unsafe extern "C" fn bz_read(error: *mut i32, reader: *mut Reader, buffer: *mut u8, length: i32) -> i32 {
    if reader.is_null() || buffer.is_null() || length < 0 {
        report(error, BZ_PARAM_ERROR);
        return 0;
    }
    if length == 0 {
        report(error, BZ_OK);
        return 0;
    }
    let output = std::slice::from_raw_parts_mut(buffer, length as usize);
    match (*reader).decoder.read(output) {
        Ok((count, ended)) => {
            report(error, if ended { BZ_STREAM_END } else { BZ_OK });
            count as i32
        }
        Err(code) => {
            report(error, code);
            0
        }
    }
}

/// Frees the reader; the game still owns (and closes) its file.
unsafe extern "C" fn bz_read_close(error: *mut i32, reader: *mut Reader) {
    report(error, BZ_OK);
    if !reader.is_null() {
        drop(Box::from_raw(reader));
    }
}

/// `BZ2_bzBuffToBuffDecompress`: `length` tells how much room there is, and then how much came out.
unsafe extern "C" fn decompress_memory(
    output: *mut u8,
    length: *mut u32,
    input: *const u8,
    input_length: u32,
    small: i32,
    verbosity: i32,
) -> i32 {
    if output.is_null()
        || length.is_null()
        || input.is_null()
        || !(0..=1).contains(&small)
        || !(0..=LARGEST_VERBOSITY).contains(&verbosity)
    {
        return BZ_PARAM_ERROR;
    }
    let input = std::slice::from_raw_parts(input, input_length as usize);
    let output = std::slice::from_raw_parts_mut(output, *length as usize);
    let mut decoder = Decoder::new(Memory(input), &[]);
    let mut made = 0;
    loop {
        // One byte of our own shows whether more would come than there is room for.
        let mut spare = [0];
        let room = &mut output[made..];
        let full = room.is_empty();
        match decoder.read(if full { &mut spare } else { room }) {
            Ok((count, _)) if full && count > 0 => return BZ_OUTBUFF_FULL,
            Ok((count, true)) => {
                *length = (made + count) as u32;
                return BZ_OK;
            }
            Ok((count, false)) => made += count,
            Err(code) => return code,
        }
    }
}

/// A block of memory as the decoder's source, given out once.
struct Memory<'a>(&'a [u8]);

impl Source for Memory<'_> {
    fn fill(&mut self, buffer: &mut Vec<u8>) -> Result<(), i32> {
        buffer.clear();
        buffer.extend_from_slice(std::mem::take(&mut self.0));
        Ok(())
    }
}

impl Source for HostFile {
    fn fill(&mut self, buffer: &mut Vec<u8>) -> Result<(), i32> {
        buffer.resize(BZ_MAX_UNUSED, 0);
        // The game's open file; `BZ2_bzReadOpen` checked it is not null.
        let (count, failed) = unsafe {
            let count = libc::fread(buffer.as_mut_ptr().cast(), 1, BZ_MAX_UNUSED, self.0);
            (count, libc::ferror(self.0) != 0)
        };
        buffer.truncate(count);
        if failed {
            return Err(BZ_IO_ERROR);
        }
        Ok(())
    }
}
