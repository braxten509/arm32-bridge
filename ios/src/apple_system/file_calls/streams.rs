//! `FILE *` calls: closing, single characters, stream locks, 64-bit positions and temporary files.
//!
//! Used by `super::register`. A game's `FILE *` is the host's own. Uses
//! `crate::apple::core_data::foundation` (the app's `tmp` folder), `crate::loader::symbols`,
//! host `libc`.
//!
//! Apple's `putc_unlocked` is inline code that fills the stream's buffer itself and calls
//! `__swbuf` when there is no room; `getc_unlocked` does the same with `__srget`. Android's `FILE` begins with the same fields as Apple's, so
//! it works on the phone; the PC build's (glibc) does not, and such a game can't run there.
//!
//! Main parts, in order: host declarations, `register`, `fclose`, `__swbuf`, `__srget`, and `tmpfile`.

use std::ffi::CString;

use crate::apple::core_data::foundation;
use crate::loader::symbols::Registry;

/// Unfinished name of a temporary file; `mkstemp` fills in the X's.
const TEMPORARY_NAME: &str = "tmp.XXXXXX";

extern "C" {
    fn flockfile(file: *mut libc::FILE);
    fn funlockfile(file: *mut libc::FILE);
    // off_t is 64 bits on every ARM64 system.
    fn fseeko(file: *mut libc::FILE, offset: i64, whence: i32) -> i32;
    fn ftello(file: *mut libc::FILE) -> i64;
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("fclose", ios_fclose as usize);
    registry.function("fgetc", libc::fgetc as usize);
    registry.function("flockfile", flockfile as usize);
    registry.function("funlockfile", funlockfile as usize);
    registry.function("fseeko", fseeko as usize);
    registry.function("ftello", ftello as usize);
    registry.function("__swbuf", ios_swbuf as usize);
    registry.function("__srget", ios_srget as usize);
    registry.function("tmpfile", ios_tmpfile as usize);
}

/// Closes a stream; no stream at all is an error the game may ignore, as Apple has it. Android's own stops the program.
unsafe extern "C" fn ios_fclose(file: *mut libc::FILE) -> i32 {
    if file.is_null() {
        crate::apple_system::set_host_errno(libc::EFAULT);
        return libc::EOF;
    }
    libc::fclose(file)
}

/// Writes the character the game's inline `putc` had no room for.
unsafe extern "C" fn ios_swbuf(character: i32, file: *mut libc::FILE) -> i32 {
    libc::fputc(character, file)
}

/// Fills the buffer the game's inline `getc` found empty, and takes the first character.
unsafe extern "C" fn ios_srget(file: *mut libc::FILE) -> i32 {
    libc::fgetc(file)
}

/// `tmpfile`: a file in the app's `tmp` folder that has no name from the start, so it goes when
/// closed. (The host's own looks in folders an Android app can't write.)
extern "C" fn ios_tmpfile() -> *mut libc::FILE {
    let template = format!("{}/tmp/{TEMPORARY_NAME}", foundation::home());
    let Ok(template) = CString::new(template) else {
        crate::apple_system::set_host_errno(libc::ENOENT);
        return std::ptr::null_mut();
    };
    let mut template = template.into_bytes_with_nul();
    let descriptor = unsafe { libc::mkstemp(template.as_mut_ptr().cast()) };
    if descriptor < 0 {
        return std::ptr::null_mut();
    }
    unsafe {
        libc::unlink(template.as_ptr().cast());
        let file = libc::fdopen(descriptor, c"w+".as_ptr());
        if file.is_null() {
            libc::close(descriptor);
        }
        file
    }
}
