# libc++ for 64-bit iPhone games

Newer iPhone games call LLVM's libc++ (`std::__1` strings, streams, locale, threads, shared
pointers) instead of Apple's older GNU libstdc++ (`ios/cxxrt/`). This folder builds libc++ from the
same pinned, hash-checked LLVM 19.1.7 sources as `ios/guest32-cxx/` (its `fetch.sh`), for Apple's
arm64 ABI, and joins it with the older runtime into one object.

| File | What |
|---|---|
| `build.sh` | compiles every libc++ source and `glue/`, renames the C calls, writes `imports.c` and `exports.txt` |
| `config/__config_site` | libc++ settings |
| `glue/exception_pointer.cpp` | `std::exception_ptr` and the few members libc++ keeps in exception files left out here |
| `runtime/` | additions to the older runtime: exception reference counts, sized and aligned `new`/`delete`, `std::` exception constructors |
| `runtime_exports.txt` | the names `runtime/` adds |

`ios/build.rs` runs it (through `ios/build/cxx_newer.rs`) for both Linux and Android.
`ios/src/loader/cxx_newer.rs` connects it to the C stand-ins at startup.

## Why Apple-target code made into ELF

clang compiles each source for `arm64-apple-ios12.0` to LLVM bitcode, and `llc` turns that into ELF
objects for `arm64-apple-ios12.0-elf`. The compiler then gives Apple's ABI by itself: variadic
arguments on the stack, packed stack arguments, x18 left alone, signed `char`, 64-bit `long double`,
the alternate (arm64) `std::string` layout, Apple's mangled names and type_info comparison.
Compiling for the host with a prelude (as `ios/cxxrt/` does) would need each of these patched into
libc++ by hand, and a missed one would only show in a game.

This llc mode is unusual: it crashes on `thread_local` variables. libc++'s sources have none, and a
new LLVM that adds one fails the build rather than the game.

## One runtime

Both libraries share `__cxa_*`, the unwinder, `operator new`, and the `std::exception` family, so
an exception thrown by either is caught by the game the same way. libc++abi is not built, and
libc++'s `exception.cpp`, `stdexcept.cpp`, `typeinfo.cpp` and `new*.cpp` are left out. Every name
is local in the joined object, so none can clash with Android's libc++.

The older runtime is compiled with `-fc++-abi=arm`, Apple arm64's rules: constructors and
destructors return `this`, and libc++ and games use the returned pointer. The hand-written ones in
`runtime/standard_errors.cc` must return it too.

`std::exception_ptr` needs a reference count the GCC runtime lacked: `__cxa_exception` has one more
field, and `std::rethrow_exception` throws a second header that points to the first object.

## C calls

libc++ calls Apple's C library. Each call is renamed to `gamebridge_apple_<name>`, a jump through a
slot that is filled at startup with the stand-in the game's own call reaches. Names with no
registered stand-in are answered by `ios/src/loader/cxx_newer_fallbacks.rs`, as the C locale.
libc++'s static constructors (`std::cout`, the classic locale) run after the slots are filled.

## Limits

- Only the C locale: `std::locale("en_US.UTF-8")` throws, as for a locale that isn't there.
- Not built: C++20 atomic waits and barriers, `std::print`, `<filesystem>`, time zones,
  `__cxa_demangle`.
- The library's own type_info is marked "unique" (its symbols are hidden), where Apple's exported
  one is not. Games import these, so they match by address.
- A game built with the old GNU headers makes its own type_info for classes without a key function
  (`std::out_of_range`). The older runtime's copy lacks Apple's "not unique" bit, so catching that
  exact class when the runtime threw it doesn't match; a base class does.
