//! Cargo build script for the iPhone layer: generates Objective-C method types and builds the C++ runtimes.
//!
//! Invoked by Cargo when building the `gamebridge-ios` crate. Uses `build/method_types.rs` and
//! `build/source_scan.rs` for type encodings, `cc` and LLVM tools for the 64-bit C++ runtime in `ios/cxxrt/`,
//! `build/cxx_newer.rs` for the 64-bit libc++ (`ios/libcxx64/`), joined into the same object, and
//! `ios/guest32-cxx/build.sh` for the 32-bit C++ runtime. `build/swift_libraries.rs` packs Swift's libraries.
//!
//! `build/xml_library.rs` builds libxml2.
//!
//! Every 64-bit C++ runtime object is joined into one and localized so nothing collides with the host C++
//! library or unwinder. Only `gamebridge_cxxrt_exports` (built from `ios/cxxrt/exports.txt`, produced by
//! `ios/tools/cxxrt-exports.sh`, and libc++'s names), `gamebridge_unwind_add_image` and libc++'s
//! `gamebridge_apple_imports` and `gamebridge_apple_start` remain visible.
//!
//! Main parts, in order: build constants, `main` (method-type generation plus the 64-bit C++ runtime build on
//! `aarch64`), `guest32_cxx` (32-bit C++ runtime build), and helpers for file listing, command execution, LLVM
//! tool lookup, and export-table generation.

#[path = "build/cxx_newer.rs"]
mod cxx_newer;
#[path = "build/guest_libraries.rs"]
mod guest_libraries;
#[path = "build/method_types.rs"]
mod method_types;
#[path = "build/source_scan.rs"]
mod source_scan;
#[path = "build/swift_libraries.rs"]
mod swift_libraries;
#[path = "build/xml_library.rs"]
mod xml_library;

use std::path::{Path, PathBuf};
use std::process::Command;

const DEFAULT_PARALLEL_JOBS: usize = 4;
const DEFAULT_NDK_RELATIVE_PATH: &str = "Android/Sdk/ndk/30.0.16248370";
const CXX_SOURCE_FOLDERS: &[&str] = &["src", "libsupc++", "unwind", "glue"];
const CXX_COMPILE_FLAGS: &[&str] = &[
    "-c",
    "-O2",
    "-fPIC",
    "-std=gnu++98",
    "-nostdinc++",
    // Apple arm64's C++ rules, as the games and libc++ are built: constructors and destructors
    // return `this`, which their callers then use.
    "-fc++-abi=arm",
    "-fsigned-char",
    "-fvisibility=hidden",
    "-fvisibility-global-new-delete=force-hidden",
    "-fexceptions",
    "-frtti",
    "-mno-outline-atomics",
    "-w",
    "-D_GAMEBRIDGE_CXXRT=1",
    "-include",
    "gamebridge_prelude.h",
];
const UNWINDER_COMPILE_FLAGS: &[&str] = &[
    "-c",
    "-O2",
    "-fPIC",
    "-std=gnu99",
    "-fvisibility=hidden",
    "-mno-outline-atomics",
    "-w",
];
const EXPORT_TABLE_COMPILE_FLAGS: &[&str] = &["-c", "-O1", "-fPIC", "-fvisibility=hidden"];
/// The memory functions the C++ runtime uses. Each is pointed at the game's own heap
/// (`gamebridge_heap_<name>`, apple_system/heap.rs), so `new` and `malloc` give the same kind of memory.
const HEAP_FUNCTIONS: &[&str] = &["malloc", "calloc", "realloc", "free", "posix_memalign"];
const JOIN_LINKER_SCRIPT: &str = "SECTIONS {\n  .text.gamebridge_cxxrt : {\n    HIDDEN(gamebridge_cxxrt_text_start = .);\n    *(.text .text.*)\n    HIDDEN(gamebridge_cxxrt_text_end = .);\n  }\n  .data.rel.ro.gamebridge_cxx_constructors : {\n    HIDDEN(gamebridge_cxx_constructors_start = .);\n    KEEP(*(SORT_BY_NAME(gamebridge_cxx_constructors.*)))\n    HIDDEN(gamebridge_cxx_constructors_end = .);\n  }\n}\n";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    method_types::generate();
    println!("cargo:rerun-if-changed=cxxrt");
    let has_feature = |name: &str| std::env::var_os(format!("CARGO_FEATURE_{name}")).is_some();
    swift_libraries::build(has_feature("SWIFT_LIBRARIES"));
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("aarch64") {
        return;
    }
    if has_feature("GAMES_32_BIT") {
        guest32_cxx();
        guest_libraries::build();
    }
    let ios_folder = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    xml_library::build(&ios_folder.join("../vendor"));
    let root = ios_folder.join("cxxrt");
    let output_folder = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("cxxrt");
    std::fs::create_dir_all(&output_folder).unwrap();

    let mut sources = Vec::new();
    for folder in CXX_SOURCE_FOLDERS {
        for entry in std::fs::read_dir(root.join(folder)).unwrap() {
            let path = entry.unwrap().path();
            if path
                .extension()
                .is_some_and(|extension| extension == "cc" || extension == "c")
            {
                sources.push(path);
            }
        }
    }
    sources.extend(cxx_newer::runtime_sources(&ios_folder));
    sources.sort();
    let newer = cxx_newer::build(&ios_folder, &output_folder.join("libcxx64"));
    let older_names = std::fs::read_to_string(root.join("exports.txt")).unwrap();
    let table_path = output_folder.join("exports_table.c");
    std::fs::write(&table_path, export_table(&(older_names + &newer.exports))).unwrap();

    let build = cc::Build::new();
    let cxx_compiler = build.clone().cpp(true).get_compiler();
    let cc_compiler = build.get_compiler();
    let include_flag = |name: &str| format!("-I{}", root.join(name).display());
    let cxx_flags: Vec<String> = CXX_COMPILE_FLAGS
        .iter()
        .map(|flag| flag.to_string())
        .chain([
            include_flag("adapt"),
            include_flag("include"),
            include_flag("libsupc++"),
        ])
        .collect();
    // The unwinder (C): GCC's DWARF unwinder and Game Bridge's glue.
    let unwinder_flags: Vec<String> = UNWINDER_COMPILE_FLAGS
        .iter()
        .map(|flag| flag.to_string())
        .chain([include_flag("unwind"), include_flag("libsupc++")])
        .collect();

    // Compile in parallel: about 50 files.
    let threads = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(DEFAULT_PARALLEL_JOBS);
    let objects: Vec<PathBuf> = sources
        .iter()
        .map(|source| {
            let folder = source
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .replace('+', "x");
            output_folder.join(format!("{folder}-{}.o", source.file_stem().unwrap().to_string_lossy()))
        })
        .collect();
    let jobs: Vec<(PathBuf, PathBuf)> = sources.iter().cloned().zip(objects.iter().cloned()).collect();
    let queue = std::sync::Mutex::new(jobs.into_iter());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let Some((source, object)) = queue.lock().unwrap().next() else {
                    break;
                };
                let is_cxx_source = source.extension().is_some_and(|extension| extension == "cc");
                let mut command = if is_cxx_source {
                    cxx_compiler.to_command()
                } else {
                    cc_compiler.to_command()
                };
                command
                    .args(if is_cxx_source { &cxx_flags } else { &unwinder_flags })
                    .arg(&source)
                    .arg("-o")
                    .arg(&object);
                run(command, &format!("compiling {}", source.display()));
            });
        }
    });
    let table_object = output_folder.join("exports_table.o");
    let mut command = cc_compiler.to_command();
    command
        .args(EXPORT_TABLE_COMPILE_FLAGS)
        .arg(&table_path)
        .arg("-o")
        .arg(&table_object);
    run(command, "compiling the export table");
    let imports_object = output_folder.join("imports.o");
    let mut command = cc_compiler.to_command();
    command
        .args(EXPORT_TABLE_COMPILE_FLAGS)
        .arg(&newer.imports_source)
        .arg("-o")
        .arg(&imports_object);
    run(command, "compiling libc++'s jumps into Apple's C library");

    // One object, then every name it defines made local except the table
    // (and the unwinder's image registration). All of the runtime's code
    // goes into one section between two marks, so the unwinder knows which
    // frames are its own.
    let script_path = output_folder.join("join.ld");
    std::fs::write(&script_path, JOIN_LINKER_SCRIPT).unwrap();
    // Joining first keeps one copy of each inline function (COMDAT group);
    // then the groups, now single, are dropped so the sections can be merged.
    let tools_folder = llvm_tools(&build);
    let first_joined = output_folder.join("gamebridge_cxxrt-groups.o");
    let mut command = cxx_compiler.to_command();
    command
        .args(["-r", "-nostdlib", "-fuse-ld=lld", "-o"])
        .arg(&first_joined)
        .args(&objects)
        .args(&newer.objects)
        .arg(&table_object)
        .arg(&imports_object);
    run(command, "joining the C++ runtime objects");
    let mut command = Command::new(tools_folder.join("llvm-objcopy"));
    command.args(["--remove-section=.group"]).arg(&first_joined);
    run(command, "dropping the joined object's COMDAT groups");
    let joined_object = output_folder.join("gamebridge_cxxrt.o");
    let mut command = cxx_compiler.to_command();
    command
        .args(["-r", "-nostdlib", "-fuse-ld=lld"])
        .arg(format!("-Wl,-T,{}", script_path.display()));
    command.arg("-o").arg(&joined_object).arg(&first_joined);
    run(command, "merging the C++ runtime's code");
    let mut command = Command::new(tools_folder.join("llvm-objcopy"));
    command.arg("--localize-hidden");
    for name in HEAP_FUNCTIONS {
        command.arg(format!("--redefine-sym={name}=gamebridge_heap_{name}"));
    }
    command.arg(&joined_object);
    run(command, "making the C++ runtime's names local");
    let archive_path = output_folder.join("libgamebridge_cxxrt.a");
    let _ = std::fs::remove_file(&archive_path);
    let mut command = Command::new(tools_folder.join("llvm-ar"));
    command.arg("rcs").arg(&archive_path).arg(&joined_object);
    run(command, "archiving the C++ runtime");
    println!("cargo:rustc-link-search=native={}", output_folder.display());
    println!("cargo:rustc-link-lib=static=gamebridge_cxxrt");
}

/// Ensures the 32-bit guest C++ runtime is built and exposes its paths to Cargo.
///
/// The 32-bit ARM library (see `guest32-cxx/README.md`) is a build output rather than a tracked
/// artifact. When missing, this runs `guest32-cxx/build.sh test` into a folder hashed from
/// `guest32-cxx/` so rule or glue edits trigger a fresh build without colliding across checkouts.
fn guest32_cxx() {
    println!("cargo:rerun-if-env-changed=GUEST32_CXX_OUT");
    let folder = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("guest32-cxx");
    println!("cargo:rerun-if-changed={}", folder.display());
    let output_folder = std::env::var("GUEST32_CXX_OUT").map(PathBuf::from).unwrap_or_else(|_| {
        let mut files = Vec::new();
        list_files(&folder, &mut files);
        files.sort();
        let mut hasher = std::hash::DefaultHasher::new();
        for file in &files {
            std::hash::Hash::hash(file.strip_prefix(&folder).unwrap(), &mut hasher);
            std::hash::Hash::hash(&std::fs::read(file).unwrap(), &mut hasher);
        }
        let cache_path = format!(
            ".cache/gamebridge/guest32-cxx/out-{:016x}",
            std::hash::Hasher::finish(&hasher)
        );
        PathBuf::from(std::env::var("HOME").unwrap()).join(cache_path)
    });
    let library_path = output_folder.join("libguest32cxx.so");
    if !library_path.exists()
        || !output_folder.join("test/libcxxtest.so").exists()
        || !output_folder.join("test/libgnutest.so").exists()
    {
        let mut command = Command::new("bash");
        command
            .arg(folder.join("build.sh"))
            .arg("test")
            .env("GUEST32_CXX_OUT", &output_folder);
        run(command, "building the 32-bit C++ runtime (guest32-cxx/build.sh test)");
    }
    println!("cargo:rerun-if-changed={}", library_path.display());
    println!("cargo:rustc-env=GUEST32_CXX_LIBRARY={}", library_path.display());
    println!("cargo:rustc-env=GUEST32_CXX_OUT_DIR={}", output_folder.display());
}

fn list_files(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            list_files(&path, files);
        } else {
            files.push(path);
        }
    }
}

fn run(mut command: Command, description: &str) {
    let status = command
        .status()
        .unwrap_or_else(|error| panic!("{description}: could not start ({error})"));
    assert!(status.success(), "{description} failed: {command:?}");
}

/// The folder with llvm-objcopy and llvm-ar: next to the archiver cc uses,
/// or the NDK's (NDK, default ~/Android/Sdk/ndk/30.0.16248370).
fn llvm_tools(build: &cc::Build) -> PathBuf {
    let archiver = build.get_archiver();
    let program = PathBuf::from(archiver.get_program());
    if let Some(folder) = program.parent().filter(|folder| folder.join("llvm-objcopy").exists()) {
        return folder.to_path_buf();
    }
    ndk_tools()
}

fn ndk_tools() -> PathBuf {
    let ndk_root = std::env::var_os("NDK")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(DEFAULT_NDK_RELATIVE_PATH));
    ndk_root.join("toolchains/llvm/prebuilt/linux-x86_64/bin")
}

/// C source of the table: { Apple name without its leading "_", address, 1 if data }, from lines
/// of "F name" or "D name". A name listed twice is taken once.
fn export_table(text: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    let mut declarations = String::new();
    let mut rows = String::new();
    for (index, line) in text
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .filter(|line| seen.insert(line.split_once(' ').unwrap().1))
        .enumerate()
    {
        let (kind, name) = line.split_once(' ').unwrap();
        declarations.push_str(&format!("extern char s{index} __asm__(\"{name}\");\n"));
        rows.push_str(&format!("  {{\"{name}\", &s{index}, {}}},\n", u8::from(kind == "D")));
    }
    format!(
        "struct gamebridge_cxxrt_export {{ const char* name; void* address; int data; }};\n{declarations}\
         __attribute__((visibility(\"default\"))) const struct gamebridge_cxxrt_export gamebridge_cxxrt_exports[] = {{\n{rows}  {{0, 0, 0}}\n}};\n"
    )
}
