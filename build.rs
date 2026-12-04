// Builds the 32-bit libraries the bridge carries for games (phone libraries
// that 64-bit-only phones no longer have), from the Android NDK's 32-bit ARM
// static libraries. NDK points at the NDK (default: the one in ~/Android/Sdk).
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=NDK");
    println!("cargo:rerun-if-changed=build.rs");
    let ndk = std::env::var("NDK")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap()).join("Android/Sdk/ndk/30.0.16248370"));
    let toolchain = ndk.join("toolchains/llvm/prebuilt/linux-x86_64");
    let clang = toolchain.join("bin/armv7a-linux-androideabi21-clang");
    let static_libraries = toolchain.join("sysroot/usr/lib/arm-linux-androideabi");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("guest");
    std::fs::create_dir_all(&out).unwrap();

    // libz.so: all of zlib, exported.
    let archive = static_libraries.join("libz.a");
    println!("cargo:rerun-if-changed={}", archive.display());
    let status = Command::new(&clang)
        .args(["-shared", "-fPIC", "-Wl,-soname,libz.so", "-Wl,--whole-archive"])
        .arg(&archive)
        .args(["-Wl,--no-whole-archive", "-o"])
        .arg(out.join("libz.so"))
        .status()
        .unwrap_or_else(|error| panic!("could not run the NDK's clang ({}): {error}", clang.display()));
    assert!(status.success(), "building the 32-bit libz.so failed");
    build_directory_walk(&toolchain, &clang, &static_libraries, &out);
}

/// Keep bionic's directory state, entries, and callbacks together on the 32-bit side.
fn build_directory_walk(toolchain: &Path, clang: &Path, libraries: &Path, out: &Path) {
    let archive = libraries.join("libc.a");
    let allocation = Path::new("src/android/system_calls/libc_calls/directory_allocation.c");
    println!("cargo:rerun-if-changed={}", archive.display());
    println!("cargo:rerun-if-changed={}", allocation.display());
    let objects = [
        "fts.o",
        "ftw.o",
        "scandir.o",
        "mktemp.o",
        "recallocarray.o",
        "memset_explicit.o",
    ];
    let status = Command::new(toolchain.join("bin/llvm-ar"))
        .current_dir(out)
        .arg("x")
        .arg(archive)
        .args(objects)
        .status()
        .expect("extract bionic directory functions");
    assert!(status.success(), "extracting bionic directory functions failed");

    // Only private bridge entry points may join the loader's process-wide export table.
    let exports = out.join("directory.exports");
    std::fs::write(&exports, "{ global: bridge_file_*; local: *; };\n").unwrap();
    let mut link = Command::new(clang);
    link.args([
        "-O2",
        "-fPIC",
        "-shared",
        "-nostartfiles",
        "-Wl,--hash-style=sysv,-z,defs",
    ])
    .arg(format!("-Wl,--version-script={}", exports.display()))
    .arg(allocation)
    .args(objects.map(|name| out.join(name)));
    for name in [
        "fts_open",
        "fts_read",
        "fts_children",
        "fts_set",
        "fts_close",
        "ftw",
        "nftw",
        "scandir",
        "_mktemp",
    ] {
        link.arg(format!("-Wl,--defsym,bridge_file_{name}={name}"));
    }
    let status = link
        .arg("-o")
        .arg(out.join("filesystem.so"))
        .status()
        .expect("link directory functions");
    assert!(status.success(), "linking bionic directory functions failed");
}
