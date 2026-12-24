# C++ runtime for iPhone games (libstdc++.6)

Games built against Apple's GNU libstdc++ (`/usr/lib/libstdc++.6.dylib`,
old copy-on-write `std::string`, GCC 4.2.1 streams) get this library's
functions and data. `ios/build.rs` compiles it for the host (arm64 Linux and
Android) with Apple's arm64 layouts, joins it into one object and makes all
of its names private; `ios/src/cxx.rs` registers the Apple names listed in
`exports.txt` (made by `ios/tools/cxxrt-exports.sh`).

| Folder | From | What |
|---|---|---|
| `include/`, `src/` | Apple's libstdcxx-104.1 (github.com/apple-oss-distributions/libstdcxx), GCC 4.2.1 based | headers and library sources (strings, streams, locale, trees, lists) |
| `libsupc++/` | GCC 4.2.1 `libstdc++-v3/libsupc++` (+ `gcc/unwind-pe.h`) | type information, `__cxa_*` exceptions, personality routine, `new`/`delete` |
| `unwind/` | GCC 4.2.1 `gcc/unwind-dw2.c`, `unwind.inc` and headers; `gamebridge_unwind.*` is Game Bridge's | the unwinder: DWARF CFI, Apple compact unwind, register save/restore |
| `glue/` | Game Bridge | Objective-C exceptions on the C++ ones (as objc4) |
| `adapt/` | Game Bridge | `gamebridge_prelude.h`: Apple's 128-byte `mbstate_t`, `wint_t`, ctype classes |
| | | `ios/libcxx64/` adds libc++ and a few `std::` members to the same object; `eh_*` and `unwind-cxx.h` count references for its `std::exception_ptr` |
| `test/` | Game Bridge | `throw_test`: arm64 iPhone program (C++ and Objective-C++) for the exception unit test (`ios/tools/build-cxx-test.sh`) |

It is compiled with `-fc++-abi=arm`, so constructors and destructors return `this` as on Apple arm64.

Changes to the GCC/Apple files are marked `GAME BRIDGE`. Apple-specific
points kept or matched: `streamoff` is `long long`, `fpos` holds the 128-byte
`mbstate_t`, `char` is signed, Darwin `ctype_base` masks (answered by
libSystem's rune table), a `basic_filebuf` lock is 64 bytes, RTTI names with
bit 63 set compare by string (`__GXX_NONUNIQUE_RTTI_BIT`), file streams open
paths through libSystem's `fopen` path mapping. Left out of the exported
names: `long double` entry points (Apple's is 64-bit, the host's 128-bit),
functions taking a host `FILE*`, and variadic or `va_list` functions (Apple's
arm64 passes variadic arguments on the stack; only `std::__convert_from_v`,
which no known game imports).

The unwinder walks frames of the game's Mach-O code, of this runtime and of
Game Bridge's Rust code, so a game catches what Apple's methods raise and what
its own blocks throw through them. Rust cleanups can't run then (an
`extern "C"` function may not unwind): host code must not raise, or call the
game, while it holds a lock. An exception with no handler, or one that would
pass through a system library, ends as uncaught (`std::terminate`, logged as
STOP) with nothing unwound.

License: GPL version 2 or later with the GCC runtime library exception
(see each file's header and `COPYING`).
