//! `libbz2`: packing and unpacking bzip2 files, streams and blocks of memory.
//!
//! Used by `crate::apple::register`. Android has no public `libbz2`, so this is the library's Rust
//! edition. A game's `FILE *` is the host's own. Uses `libbz2_rs_sys` and `crate::loader::symbols`.
//!
//! Main parts, in order: `register` and the version.

use crate::loader::symbols::Registry;

/// Registers every public call of the library.
pub fn register(registry: &mut Registry) {
    macro_rules! same {
        ($($name:ident),* $(,)?) => {
            $( registry.function(stringify!($name), libbz2_rs_sys::$name as usize); )*
        };
    }
    same!(
        BZ2_bzBuffToBuffCompress,
        BZ2_bzBuffToBuffDecompress,
        BZ2_bzCompress,
        BZ2_bzCompressEnd,
        BZ2_bzCompressInit,
        BZ2_bzDecompress,
        BZ2_bzDecompressEnd,
        BZ2_bzDecompressInit,
        BZ2_bzRead,
        BZ2_bzReadClose,
        BZ2_bzReadGetUnused,
        BZ2_bzReadOpen,
        BZ2_bzWrite,
        BZ2_bzWriteClose,
        BZ2_bzWriteClose64,
        BZ2_bzWriteOpen,
        BZ2_bzclose,
        BZ2_bzdopen,
        BZ2_bzerror,
        BZ2_bzflush,
        BZ2_bzopen,
        BZ2_bzread,
        BZ2_bzwrite,
    );
    registry.function("BZ2_bzlibVersion", version as usize);
}

/// The version an iPhone's library says it is.
extern "C" fn version() -> *const std::ffi::c_char {
    c"1.0.8, 13-Jul-2019".as_ptr()
}
