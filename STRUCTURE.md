# STRUCTURE.md: where things go and how code is written

**Every agent and every person changing this project reads this file first.**

This file is the law for the project's layout. `tools/structure/check_structure.py` reads it and refuses a git save (a
commit) that breaks it. To add a folder, a new kind of file or a long-file exception, **change this file first**, in the
same commit as the change. A commit that only works because the check was skipped (`--no-verify`) is not allowed.

The owner set these rules on 2026-12-03 so the code stays modular, reusable and easy for a person to find and read.

## Run the check

```
python3 tools/structure/check_structure.py             # the whole project
python3 tools/structure/check_structure.py src/android # only the problems under one folder
```

It runs by itself before every commit (git hook `tools/githooks/pre-commit`, turned on with
`git config core.hooksPath tools/githooks`; a fresh checkout must run that line once). The same folder also holds
`tools/githooks/pre-push`, which blocks owner-only branches from being pushed to the public repo.

## The layout

| Folder | What goes here |
|---|---|
| `src/translator/` | The 32-bit to 64-bit chip instruction translator, shared by 32-bit Android and 32-bit iPhone games. |
| `src/engine/` | The shared 32-bit program runner: memory map, program loader, execution loop, and logging. |
| `src/android/` | Android 32-bit bridge: app entry, Java bridge, performance hints, sound preload, and `system_calls/` for Android system, graphics, and sound functions. |
| `src/iphone_32bit/` | The 32-bit iPhone program host inside the shared 32-bit engine. |
| `src/offline_servers/` | Offline stand-in servers for games whose original servers have shut down. |
| `offline_engine/` | Shared offline play engine (vault storage, HTTP matching, catalog crawlers, diagnostics, and socket replay), used by 32-bit Android, 64-bit Android, and iPhone. |
| `src/game_tweaks/` | Optional per-game enhancements isolated from the main engine (Flash menus, custom stores, zoom, texture packs, wrap hooks). |
| `converter/` | The APK and bundle rebuilder (Rust converter plus its Java startup helper). |
| `pacer/` | The 64-bit frame-rate helper (Rust library plus its Java loader). |
| `offline/` | The Java offline network helper packed into converted APKs. |
| `ios/src/loader/` | Apple program loader, symbol table, missing-function trap, Android screen link, and startup runner. |
| `ios/src/apple_objects/` | Apple's Objective-C object runtime, message dispatch, reflection, and forwarding. |
| `ios/src/apple_system/` | Apple's low-level C system layer: memory, files, threads, networking, timers, Mach calls, and the shared error-number table. |
| `ios/src/apple/shared/` | Shared Apple object base, memory counting, shared no-op stubs, and shared message/property helpers. |
| `ios/src/apple/core_data/` | Apple core data types: strings, lists, maps, dates, numbers, files, plists, JSON, XML, regex, predicates, locks, operations, run loop, errors, crypto, and keychain. |
| `ios/src/apple/screens/` | Apple windows, views, controls, buttons, labels, text boxes, tables, storyboards, nibs, touches, gestures, typing, pickers, and alerts. |
| `ios/src/apple/graphics/` | Apple 2D drawing, shapes, text drawing, pictures, layers, animations, OpenGL ES, EAGL, PVRTC textures, texture cache, and vsync. |
| `ios/src/apple/audio/` | Apple sound mixer, OpenAL, audio queues, audio files, and resampling. |
| `ios/src/apple/media/` | Apple video players, asset readers, CoreVideo, photos, and web views. |
| `ios/src/apple/services/` | Game Center, StoreKit, network status, contacts, and unavailable-service responses (ads, mail, location). |
| `ios/src/iphone_32bit/` | The 32-bit iPhone adapter (`apple/` for Apple C functions, `objects/` for 32-bit objects, `game_fixes/` for isolated per-game fixes). |
| `ios/src/own_tests/` | The runner of the own tests, which are inside the PC program (`ios-run own-tests`, feature `own_tests`). |
| `ios/parts/`, `ios/src/<part>.rs`, `ios/src/lib.rs` | The iPhone layer is built in parts, each on top of the ones before it: base, graphics, audio, media, screens, services, and the rest (`lib.rs`: 32-bit games, the start and the way in from Android). `ios/parts/<part>/` holds a part's build recipe and `ios/src/<part>.rs` lists its modules, so one folder under `ios/src/apple/` may have files in two parts. `ios/parts/own_test/` is the `#[own_test]` mark. |
| `ios/src/doors/`, `ios/src/open_doors.rs` | The doors: the few functions a lower part calls in a higher one, listed by the lower part and opened at the start. |
| `ios/iphone_32bit_reader/` | Pure-Rust 32-bit Apple program reader and memory planner. |
| `ios/libcxx64/` | Build of LLVM's libc++ for 64-bit iPhone games and its additions to the C++ runtime. |
| `ios/build/`, `ios/tools/` | iOS build helpers and PC/phone run scripts. |
| `android/` | The Game Bridge phone app (`app/` split by feature, `iphone-launcher/` template, `tools/`, `art/`, `gradle/`). |
| `android-link-stubs/` | Minimal Android NDK link stub needed for cross-compiling. |
| `tools/` | Build, convert, stand-in, and check scripts; `tools/structure/` is the structure check and `tools/githooks/` holds git hooks. |
| `docs/` | Architecture plans, debugging logs, `docs/structure_old_files.txt`, and in `docs/licenses/` the license texts the app shows that no other folder holds. |
| `tests/` | Shared integration tests and 32-bit guest self-tests. |
| `vendor/`, `ios/cxxrt/`, `ios/guest32-cxx/` | Third-party code (Unicorn engine and Apple's libstdc++ runtime); skipped by our code rules. |

### Where does it go?

- New 32-bit chip instructions go in `src/translator/`. Shared 32-bit memory or loading code goes in `src/engine/`.
- A new Android system function goes in `src/android/system_calls/`. Never put Android code inside `src/translator/` or `src/engine/`.
- A new Apple framework feature goes in the matching folder under `ios/src/apple/` (`core_data/`, `screens/`, `graphics/`, `audio/`, `media/`, or `services/`).
- A helper or stub used by a second Apple file moves to `ios/src/apple/shared/` (or `ios/src/apple_system/` for C/error helpers). Never copy it.
- Anything built for a single game (optional tweak, dead-server pack, or game-specific bug fix) goes in `src/game_tweaks/`, `src/offline_servers/`, or `ios/src/iphone_32bit/game_fixes/`. Never mix it into general engine code.
- Large test suites live in companion `*_tests.rs` files next to the code they test, so tests never push production files over 600 code lines.

## The rules

### Findable

1. **One place for each thing**, as in the layout above. Every file matches a line in the allowed block. *(checked)*
2. **Names are plain words**: file and folder names are lower case, joined by `_`, and say what the file is in everyday
   words (`translator`, not `dynarec`; `apple_system`, not `libsystem`; `screens`, not `uikit`). Each word is a whole
   word. Fixed build-tool folders (`src`, `res`) and Kotlin/Java class files follow the settings below. *(checked)*
3. **Shared things live in one place**, never copied.

### Modular and reusable

4. **Short files: at most 600 code lines per code file.** Only lines with code count: blank lines, comment lines
   and docstrings are free. A longer file is split by job (`controls.rs` gives `buttons.rs`, `labels.rs`, `tables.rs`),
   unless it is in the table "Long-file exceptions" below with its reason. *(checked)*
   **The limit is never a reason to skip work.** Never leave out a fix, a clean-up or a needed change to stay under
   it, and never squeeze code (joined lines, dropped blank lines, shorter names) to fit. Make the change; if the file
   goes over, split it by job in the same change, or add an exception.
   **Every agent may add an exception, for any reason it judges right**: add the file's row to the table with the
   reason. A row without a reason is refused by the check, and so is a row for a file that is short again.
5. **One-way layers:** `src/translator/` never imports `src/android/` or `src/game_tweaks/`.
   `src/engine/` never imports `src/android/app` or individual game tweaks (only default
   system-call hooks in `src/android/system_calls/` and the generic hook table in `src/game_tweaks/wraps`).
   `ios/src/apple/` never reaches directly into `ios/src/iphone_32bit/` (use one shared hook instead). A lower part of
   the iPhone layer never names a higher one: move the shared piece down, or add a door in `ios/src/doors/`. The phone app
   (`android/`) never duplicates APK parsing that belongs in `converter/`.
6. **No bare magic numbers.** A number that means something gets a name (a constant at the top, or a setting).

### Readable

7. **Every file opens with a note** of at least 3 lines that lets a person who has never seen the file understand
   it. It says what the file is for, what uses it, what it uses, and its main parts in the order they come.
   *(checked: it is there and long enough. The reviewer checks that it says these things.)*
8. **Names are whole words**: `player_state`, not `s`; `message`, not `msg`; `scale_factor`, not `k`. Only the
   short words in the settings (loop counters `i`, `j` and coordinates `x`, `y`, `z`, `w`, `h`) may be short. This
   covers every variable, constant, function, parameter, loop name and inline function. *(checked for the usual ways
   of making a name; the reviewer checks the rest)*
9. **Notes are easy to read.** A note (the opening note or any doc comment) of more than one paragraph starts with a
   one-line summary, then an empty comment line. The rest is split into paragraphs of at most 4 lines, each about
   one thing, with an empty comment line between them. No empty comment line at its start or end, or two in a row,
   and a paragraph ends where a sentence ends (never on "," or ";"). Lists, tags and code blocks inside a note are
   not paragraphs. A short note (up to 4 lines, one thing) needs no summary line. *(checked)*
10. **Every file has the same order inside**: imports; constants; types; public functions; private functions. The order
    follows how the code is read: what it needs, then what it does.
11. **Old code gets the new names when it is moved or split.** New code follows every rule from the start.

### Style

12. **The style tools pass.** Each line of the style block below runs a well-known tool on the files it names
    (spacing, quotes, line length, types). *(checked)* Where the tool and a rule here disagree, this file wins:
    change the tool's settings to match.

Rules without *(checked)* are checked by the reviewer of every change.

## Old files (being fixed)

Files that do not follow the rules yet are listed in [docs/structure_old_files.txt](docs/structure_old_files.txt).
The check lets a listed file be, but:

- **The list may only get shorter.** Adding a line to it is refused (the check compares it with the last commit).
- **A listed file that now passes must come off the list** (the check says so), so the list is always the true
  remaining work.
- New files never go on it.

## Long-file exceptions

A code file over the line limit (rule 4) must be here, with the reason it was put in place. Any agent may add a row,
for any reason it judges right; the reason cell must say why, or the check refuses the row.

| File | Reason |
|---|---|
| `tests/guest/selftest.cpp` | One 32-bit guest library whose single `run_all()` drives every check in one process, in order, over shared state (threads, signal handlers, the pretend Java side). Its checks are mostly macro-built ARM and Thumb instruction twins that share static helpers, and `tests/guest/build.sh` links the file as one unit, so splitting it would turn those statics into exported symbols and change the layout and addresses the bridge's guest-test runs are checked against (docs/debugging.md). It stays one file until a header-and-units split can be checked on the phone. |
| `ios/src/apple/screens/controls/sliders.rs` | One control, whose measuring, placing and drawing read the same settings. The newer looks add a second set of measures to each of those places, which belong beside the older ones they replace; `slider_tracks.rs` already holds the separable part. |
| `android/app/src/main/java/dev/braxten/gamebridge/IosGameActivity.kt` | One screen's life and the calls the engine makes to it by name. Its native methods are bound to this class's name in the engine, so moving them to another file changes the engine's entry points. |
| `ios/src/apple/screens/tables/sizing.rs` | One job, how large a row and its parts are. Each rule of the newer looks sits next to the older rule it replaces; moving them away would split one measurement over two files. |
| `ios/src/apple/services/system/time_zone.rs` | Holds `NSTimeZone`'s shared zone cache, abbreviation table, TZif `data`/`initWithName:data:` support, and Objective-C methods over one private `Zone` table; splitting would expose internal zone-table locks across modules. |

## Settings

The check reads this block. Path patterns: `*` is any name inside one folder, `**` is any depth (`**/` may be none).

```settings
max_code_lines: 600
min_note_lines: 3
paragraph_lines: 4
old_list: docs/structure_old_files.txt
# Fixed folder names required by Cargo and Android Gradle (still banned as variable names in code):
allowed_folders: src res
# Places where any file name is allowed (third-party code, pictures, Android resources, test binaries):
any_name: vendor/** ios/cxxrt/** ios/guest32-cxx/** ios/libcxx64/** android/gradle/** android/gradlew android/app/src/main/res/** android/app/src/main/assets/** android/iphone-launcher/res/** converter/assets/** converter/src/testdata/** ios/src/iphone_32bit/objects/framework_selectors.tsv android/art/** android-link-stubs/**
# Places where names may use - as well as _ (shell scripts, docs, lock files, Gradle folders):
dash_names: tools/** ios/tools/** android/tools/** docs/** build-phone.sh .cargo/** android/iphone-launcher/** ios/iphone_32bit_reader/tools/**
# Files whose names may have capitals (Markdown, Kotlin/Java classes, Cargo and Gradle files):
capital_names: **/*.md LICENSE* **/*.kt **/*.java **/Cargo.toml **/Cargo.lock **/AndroidManifest.xml **/*.gradle.kts **/*.properties
companion_endings:
# Code files the per-file code rules skip (third-party code and generated tables):
skip_code_rules: vendor/** ios/cxxrt/** ios/guest32-cxx/** ios/libcxx64/** src/android/system_calls/gles_generated.rs src/android/system_calls/vulkan_generated.rs ios/src/iphone_32bit/apple/generated.rs
# Words that may be short in names (loop counters, coordinates, and Rust's built-in number widths), and cut-down words that are not allowed:
short_words: i j x y z w h _ u8 u16 u32 u64 i8 i16 i32 i64 f32 f64
more_cut_words:
```

## Style tools

The check runs each line: `path pattern | command`. `{files}` becomes the matching files (old files left out). A
command without `{files}` runs once for the whole project; add one only once the whole project passes it.

```style
**/*.rs | rustfmt --check --edition 2021 {files}
**/*.rs | cargo clippy --quiet -p arm32-bridge -p apk-convert -p gamebridge-pacer -p guest32-image -p gamebridge-offline --tests -- -D warnings
**/*.rs | LDFLAGS="-L$PWD/android-link-stubs" cargo clippy --quiet --target aarch64-linux-android --workspace --tests --features gamebridge-ios/own_tests -- -D warnings
**/*.py | ruff check --quiet {files}
**/*.py | ruff format --check --quiet {files}
**/*.kt | ktlint {files}
**/*.sh | shellcheck {files}
```

## Allowed paths

The check reads this block. Each line is a path pattern. Lines starting with `#` are notes.

```allowed
# Root
STRUCTURE.md
AGENTS.md
CLAUDE.md
README.md
LOG.md
LICENSE
.gitignore
.editorconfig
rustfmt.toml
pyproject.toml
Cargo.toml
Cargo.lock
build.rs
build-phone.sh
.cargo/*
# Core 32-bit bridge and Android layer
src/lib.rs
src/main.rs
src/translator/**
src/engine/**
src/android/**
src/iphone_32bit/**
src/offline_servers/**
src/game_tweaks/**
# Converter, frame helper, offline helper
offline_engine/Cargo.toml
offline_engine/src/**
converter/Cargo.toml
converter/src/**
converter/java/**
converter/assets/**
pacer/Cargo.toml
pacer/build.rs
pacer/src/**
pacer/java/**
offline/java/**
# iPhone layer
ios/Cargo.toml
ios/build.rs
ios/build/**
ios/tools/**
ios/src/lib.rs
ios/src/base.rs
ios/src/graphics.rs
ios/src/audio.rs
ios/src/media.rs
ios/src/screens.rs
ios/src/services.rs
ios/src/open_doors.rs
ios/src/doors/**
ios/src/main.rs
ios/src/loader/**
ios/src/apple_objects/**
ios/src/apple_system/**
ios/src/apple/**
ios/src/own_tests/**
ios/parts/**
ios/src/iphone_32bit/**
ios/iphone_32bit_reader/**
ios/cxxrt/**
ios/guest32-cxx/**
ios/libcxx64/**
ios/swift_libraries/**
# Android phone app and launcher
android/settings.gradle.kts
android/build.gradle.kts
android/gradle.properties
android/gradlew
android/gradle/**
android/app/**
android/iphone-launcher/**
android/tools/**
android/art/**
android-link-stubs/**
# Tests, tools, docs, third-party
tests/**
tools/structure/*.py
tools/githooks/*
tools/standin/*
tools/*
docs/*.md
docs/licenses/*.txt
docs/structure_old_files.txt
docs/demo.mp4
docs/demo-poster.png
vendor/**
```
