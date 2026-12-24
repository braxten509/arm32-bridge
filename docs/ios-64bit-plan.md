# Plan: more 64-bit iPhone games

Written 2026-12-23. Status: approved by the owner on 2026-12-23; **Steps 0–3 and the Step 4 library batch are merged into `main`**.

- Steps 0, 1, 2, 3, and all 16 translation groups from the scan are merged into `main` (`3f311cc`). Stand-in symbols grew from `9,307` to `12,577`.
- Ten groups were code-reviewed before merge (`files_network`, `math_text`, `objects`, `threads_kernel`, `logging_crypto`, `small_gaps`, `screens_constants`, `queues`, `libcxx`, `loader`); six groups (`text_libraries`, `foundation`, `screens_controls`, `graphics_media`, `network`, `services`) are marked to review later once Codex Sol or Sonnet quota refills (tracked in `~/dev/arm32-bridge-games/analysis/translation-swarm-2026-12-23/notes/to-review-later.md`).
- Left out on purpose: the 86 optional Swift names (step 5), the 5 Metal texture calls, and the 2 optional names of Apple's JavaScript engine.
- Next up: review the 6 pending groups, fill the runtime-uncovered gaps below, and start Step 5 (Swift) starting from `libswiftCore.dylib`'s system version dictionary check.

## Goal

A 64-bit iPhone game that Game Bridge has never seen should start and draw without a fix made just for it.

## What the scan found

The scan compared the Apple names each game's 64-bit code asks for with the names in `ios/src`. It read files only.

| Games scanned | Needed names missing |
|---|---:|
| Infinity Blade I, Infinity Blade I HD, Crowntakers, Spellcrafter, Infinity Blade II and III, Wizards, Adventure Time (iOS 6-8 era) | 0 to 9 each |
| Adventure City (made with Apple's 2024 tools, runs on iOS 12 and up) | 613 |

All together: 622 needed names and 440 optional ones (a game must cope without an optional one).

| Apple library | Needed names missing |
|---|---:|
| System (`libSystem`) | 243 |
| Newer C++ (`libc++`) | 199 |
| Objects (`libobjc`) | 24 |
| 33 others (Foundation, UIKit, Security, text tables, ...) | 156 |

Limits of the scan:

- A name counts as present if it appears anywhere in our code, so the real gap can be a little bigger.
- "Present" does not mean "works". Only running a game shows that.
- Missing methods on classes we already have do not show up.
- Only one newer game was scanned, so its list is not proof of what most newer games need.

## Bigger gaps than single functions

1. **Only the main program file is loaded.** `loader/load.rs` keeps one program. Add-on files inside the game
   (`Frameworks/`) are never opened, their start-up code never runs, and `dlopen` hands back a pretend handle.
   Adventure City has 48 such files.
2. **No newer C++ library.** We only have Apple's older one (`libstdc++`). None of the eight older games needs the newer one.
3. **No per-thread variables** (`_tlv_bootstrap`), used by newer C++ and Swift.
4. **No newest file format** ("chained fix-ups", `loader/macho.rs`). Adventure City does not use it.
5. **No Swift.** Adventure City brings its own Swift files. Games made only for later iOS versions usually do not,
   because Apple put Swift inside iOS.
6. **No Metal**, Apple's newer graphics system. Adventure City is a Cocos game that uses OpenGL ES, which we have.

## Finding gaps from real play

Every game now adds what it misses to one lasting list on the phone (`src/engine/missing_list.rs`):
`Download/Game Bridge/logs/missing-functions.txt` for iPhone games, and `missing-functions.txt` in a converted Android
game's own folder. With the phone connected, `tools/missing_functions.py` reads them all and prints what the project
still lacks, the ones games really used first. On the PC, `IOS_MISSING_LIST=<file>` keeps the same list.

## Steps

Each step ends with a build, the existing checks, one review and a local commit. Nothing is pushed without a yes.

### Step 0: PC testing works again

- New `ios/tools/build-pc.sh` replaces the deleted `~/.cache/aarch64-cross/build.sh`, `cc` and `cxx`.
- `ios/tools/run-pc.sh`, `ios/tools/test-pc.sh` and `docs/ios-plan.md` point to it.
- `~/.cache/aarch64-sysroot` gets a `DO-NOT-CLEANUP.txt`.
- **Check:** the existing PC suite passes, and Crowntakers reaches its main menu on the PC as it did in October.

### Step 1: basic object and system functions

- The 24 object functions (`objc_alloc`, `method_getName`, `imp_implementationWithBlock`, ...) in `ios/src/apple_objects/reflect/`.
- The missing system functions, in groups: locks, threads, files, text, encryption, logging, queues, then the rest,
  in the matching files under `ios/src/apple_system/` and `ios/src/apple/core_data/crypto/`.
- Everything else the older games are missing, except the Metal texture calls, which stay out on purpose.
- **Check:** a new scan shows 0 missing object and system names, apart from a written list of any left out and why.

### Step 2: newer C++ library

- Build LLVM's `libc++` for 64-bit, from the same fixed source version the 32-bit side already uses (`ios/guest32-cxx/`),
  with Apple's layouts and private names, beside the older library.
- **Check:** all 199 names are found, and a small C++ program built for iPhone (text, streams, sort, throw and catch)
  gives the right answers. The older games still start.

### Step 3: load add-on files

- `loader/` keeps a list of loaded files instead of one. It loads the files a game asks for from its own `Frameworks/`
  folder, connects names between them, and runs start-up code in the right order.
- Real answers from `dlopen`, `dlsym`, `dladdr` and the `_dyld_*` calls.
- Crash reports and C++ exceptions work across all the files.
- Per-thread variables, and the newest file format.
- **Check:** every add-on file in Adventure City loads, and the log shows names connected between them. The older games still start.
- The newest file format can only be checked with a small program of our own until we have a game that uses it.

### Step 4: remaining Apple pieces

- The other 156 needed names, in the matching `ios/src/apple/` folders. Ads, sign-in, tracking and purchases answer
  "not available", as they do today.
- Then run Adventure City on the PC and fix what stops it, one cause at a time, with no fixes made only for it.
- **Check:** Adventure City draws its first screen on the PC, or the log names the exact next blocker.

### Step 5: Swift

- Make our objects match what the game's own Swift files expect.
- **Check:** Adventure City's Swift files start without a stop.
- Swift may stop Adventure City before its first screen. If so, this step moves ahead of the end of step 4.

### Later, each with its own plan

- **Swift for games that do not bring it.** We can't ship Apple's files, so it would mean building the open-source version.
- **Metal.** A large job. Start it only when a game we want needs it.

## What can go wrong

- Step 3 changes the loader every 64-bit game uses, so the older games are rechecked right after it.
- Two C++ libraries side by side can mix up exceptions, so step 2 checks throwing and catching with both.
- The PC can't show real speed, sound or phone-only graphics problems. Those wait for the Pixel.
- Adventure City may need its online server to get past the first screen.

## Results after Steps 1–4 (2026-12-23)

- **Rescan across all 9 64-bit games:** needed names dropped from **622** to **5** (only the 5 intentionally left-out `CVMetalTexture*` calls; Adventure City dropped from **613** to **0** needed). Optional names dropped from **440** to **88** actually missing (the **86** Swift names and **2** JavaScriptCore classes left out on purpose; 6 `_CFURLComponentsGetURL*AllowedCharacterSet` names that appeared in the text-only scan are registered dynamically in `ios/src/apple/services/extras/url_components.rs`).
- **Combined checks on `main`:** structure and Android lint pass (`2,749` files, `0` old files), all **13** live arm64 iOS sample apps pass (**209/209** checks across old/new loader formats, `libc++`, and all 10 framework batches), and **8/8** parallel runs of the `882`-test suite (+ `6` one-at-a-time) pass.
- **Crowntakers (PC, hidden & silent):** reaches its main menu and renders all `200` frames (`0` missing functions/data/classes, exit `0`) — no regressions.
- **Adventure City (PC, hidden & silent):** loads **all 48 of 48** add-on frameworks and Swift libraries (`667,480` rebases, `71,925` binds, `1,844` functions and `935` data symbols connected) and enters `libswiftCore.dylib`'s first startup constructor (`checkVersion()` → `_swift_stdlib_operatingSystemVersion()`), where it hits the exact next blocker (**Step 5: Swift**): `Unable to check API availability: system version dictionary not found` (missing `/System/Library/CoreServices/SystemVersion.plist` / system version dictionary).
- **Runtime-uncovered gaps in Adventure City (hidden from the earlier text-only scan because the words existed in comments or Rust code):**
  - 56 missing functions: `CCCryptorCreateWithMode`, `__cxa_demangle`, `_exit`, `acosh`, `acosl`, `asinh`, `atanh`, `atoll`, `cbrt`, `class_addIvar`, `clock_gettime`, `cosh`, `coshf`, `div`, `dup`, `dyld_stub_binder`, `erf`, `erfc`, `expm1`, `fdim`, `fdopen`, `frexpl`, `getline`, `hypot`, `hypotf`, `isprint`, `isxdigit`, `ldexpl`, `log1p`, `log2`, `logb`, `lrint`, `nan`, `nextafter`, `nice`, `pthread_once`, `pthread_sigmask`, `putc`, `remainder`, `remove`, `remquo`, `rewind`, `scalbn`, `setvbuf`, `sinh`, `sinhf`, `strerror_r`, `strtof`, `strtold`, `syscall`, `tanh`, `tanhf`, `tgamma`, `ungetc`, `y0`, `y1`.
  - 3 missing function-as-data binds: `ceil`, `floor`, `round`.
  - 2 missing non-JavaScriptCore classes: `NSShadow`, `UIFontDescriptor`.

## Proposed tests (not approved yet; only with the owner's yes)

1. **C++:** catches a wrong text layout or a lost exception.
2. **Two-file loading:** catches a name connected to the wrong file, or start-up code run in the wrong order.
3. **Per-thread variables:** catches two threads sharing one value.
