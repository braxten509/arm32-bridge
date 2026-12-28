#!/usr/bin/env python3
"""Writes the text of the phone app's licenses page: every part of the app and its license.

Run by `tools/build-app.sh`, which puts the result into the app's assets as `licenses.txt`; shown by
`LicensesPage.kt`. The Rust libraries and their license files come from Cargo, so a new library is
listed by itself. Parts Cargo doesn't know are listed below. A part without a license text is an error.

Main parts, in order: paths, what the app's own programs are shared under, the parts Cargo doesn't
know, choosing each Rust library's texts, and writing the page.

Usage: `python3 tools/collect_licenses.py OUTPUT`
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CXX_SOURCES = Path.home() / ".cache/gamebridge/guest32-cxx"
NDK = Path(os.environ.get("NDK", Path.home() / "Android/Sdk/ndk/30.0.16248370"))
SOURCE_PAGE = "https://github.com/braxten509/arm32-bridge"
PHONE_TARGET = "aarch64-linux-android"

INTRODUCTION = f"""\
# Game Bridge

Copyright (C) 2026 Braxten Chenay

Game Bridge is free software. It comes with no warranty. You may share it and change it under the terms \
of the GNU General Public License (GPL), version 2 or any later version. Its source, with everything \
needed to build it, is at {SOURCE_PAGE}

The app holds separate programs, and each one as built is shared under the version of the GPL that fits \
the parts in it:

GPL version 2: the bridge for 32-bit Android games (libarm32_bridge), the converter (libapkconvert) and \
the engine for 32-bit iPhone games (libgamebridge_ios_32bit). They are built with Unicorn.

GPL version 3: the engine for 64-bit iPhone games (libgamebridge_ios). It can hold Swift's \
libraries, and has no Unicorn.

GPL version 2 or later: everything else Game Bridge brings of its own.

The other parts, and their licenses in full, follow.
"""

# Parts Cargo doesn't list: (name, where it is from, the files with its license).
OTHER_PARTS = (
    (
        "Unicorn and QEMU, changed for Game Bridge (GPL version 2; some files LGPL or BSD)",
        "https://github.com/unicorn-engine/unicorn; our changes are in the source, vendor/unicorn-engine-sys",
        (
            "vendor/unicorn-engine-sys/qemu/LICENSE",
            "vendor/unicorn-engine-sys/COPYING.LGPL2",
            "vendor/unicorn-engine-sys/COPYING_GLIB",
        ),
    ),
    (
        "Swift's libraries, changed for Game Bridge (Apache 2.0 with the runtime library exception)",
        "https://github.com/swiftlang/swift; our changes are in the source, ios/swift_libraries",
        ("ios/swift_libraries/license.txt",),
    ),
    (
        "OpenCombine, changed for Game Bridge (MIT)",
        "https://github.com/OpenCombine/OpenCombine; our changes are in the source, ios/swift_libraries",
        ("ios/swift_libraries/combine/license.txt",),
    ),
    (
        "libc++, libc++abi, libunwind and compiler-rt (Apache 2.0 with the LLVM exception)",
        "https://github.com/llvm/llvm-project",
        (CXX_SOURCES / "llvm-19.1.7/libcxx/LICENSE.TXT",),
    ),
    (
        "SCOWL's English word lists, behind spell checking (free to use with its notices)",
        "http://wordlist.aspell.net",
        ("ios/src/apple/screens/controls/spelling/license.txt",),
    ),
    (
        "Tabler Icons, behind the names of iPhone symbols (MIT)",
        "https://github.com/tabler/tabler-icons",
        ("docs/licenses/tabler_icons.txt",),
    ),
    (
        "Unicode CLDR relative date patterns (Unicode-3.0)",
        "https://github.com/unicode-org/cldr",
        ("docs/licenses/unicode_cldr.txt",),
    ),
    ("libxml2 for 64-bit games (MIT)", "https://gitlab.gnome.org/GNOME/libxml2", ("vendor/libxml2/Copyright",)),
    (
        "libxml2 for 32-bit games (MIT)",
        "https://github.com/touchHLE/libxml2-dylib",
        ("vendor/guest_libxml2/COPYING.libxml2",),
    ),
)

LIBSTDCXX = """\
# libstdc++ and GCC's unwinder, changed for Game Bridge (GPL version 2 or later with the runtime exceptions)

https://github.com/apple-oss-distributions/libstdcxx and GCC 4.2.1, https://gcc.gnu.org; our changes are in the \
source, ios/cxxrt and ios/guest32-cxx

Copyright (C) Free Software Foundation, Inc.

As a special exception, you may use this file as part of a free software library without restriction. \
Specifically, if other files instantiate templates or use macros or inline functions from this file, or you \
compile this file and link it with other files to produce an executable, this file does not by itself cause \
the resulting executable to be covered by the GNU General Public License. This exception does not however \
invalidate any other reasons why the executable file might be covered by the GNU General Public License.

For the unwinder: in addition to the permissions in the GNU General Public License, the Free Software Foundation \
gives you unlimited permission to link the compiled version of this file into combinations with other programs, \
and to distribute those combinations without any restriction coming from the use of this file. (The General Public \
License restrictions do apply in other respects; for example, they cover modification of the file, and \
distribution when not linked into a combined executable.)
"""

SQLITE = """\
# SQLite (public domain)

https://www.sqlite.org/copyright.html
"""

ANDROID_PARTS = """\
# Android libraries and icons (Apache 2.0)

AndroidX (Activity, Compose, Core, Lifecycle, Material 3, WebKit and the libraries they use), Kotlin and its \
coroutines and serialization, JetBrains annotations, Guava's ListenableFuture, JSpecify, and Android's apksig, \
unchanged. The menus' icons are Google's Material Symbols. The Apache License is in full under Swift's libraries.
"""

# Words that name a license file, best first where a library offers a choice.
PREFERRED_FILES = ("LICENSE-MIT", "LICENSE-MIT.md", "LICENSE-ZLIB", "LICENSE", "LICENSE.md", "LICENSE.txt", "COPYING")
# Texts that apply besides the chosen one.
ADDED_FILES = ("LICENSE-WHATWG",)
# Whose notices Android's directory functions (build.rs) carry, besides the one in fts.h.
ANDROID_AUTHORS = r"Todd C\. Miller|Otto Moerbeek|Copyright \(C\) 2013 The Android Open Source Project"
# One for each file taken there.
MINIMUM_ANDROID_NOTICES = 6
# Libraries that carry another project's code, with that project's license inside them.
INNER_LICENSES = {
    "texture2ddecoder": ("COPYRIGHT",),
    "libmimalloc-sys": ("c_src/mimalloc/v2/LICENSE",),
    "brotli": ("LICENSE.BSD-3-Clause", "LICENSE.MIT"),
    # Its maker ships this text only with the sister library of the same project.
    "alloc-stdlib": (ROOT / "docs/licenses/alloc_stdlib.txt",),
    "rquickjs-sys": ("quickjs/LICENSE", ROOT / "docs/licenses/rquickjs.txt"),
}


def rust_libraries() -> list[dict]:
    """The packages of other people that go into the phone's programs."""
    command = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", PHONE_TARGET]
    output = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, check=True).stdout
    metadata = json.loads(output)
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    seen: set[str] = set()
    waiting = list(metadata["workspace_members"])
    while waiting:
        identity = waiting.pop()
        # A macro library runs while building; none of it is in the app.
        if identity in seen or any("proc-macro" in target["kind"] for target in packages[identity]["targets"]):
            continue
        seen.add(identity)
        for dependency in nodes[identity]["deps"]:
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]):
                waiting.append(dependency["pkg"])
    others = [packages[identity] for identity in seen - set(metadata["workspace_members"])]
    return sorted(others, key=lambda package: (package["name"], package["version"]))


def license_texts(package: dict) -> list[str]:
    """The license texts of one Rust library: one of those it offers, and any it adds."""
    folder = Path(package["manifest_path"]).parent
    chosen = [folder / name for name in PREFERRED_FILES if (folder / name).is_file()][:1]
    chosen += [folder / name for name in ADDED_FILES if (folder / name).is_file()]
    chosen += [folder / name for name in INNER_LICENSES.get(package["name"], ())]
    if package["license"] == "MPL-2.0" and not chosen:
        chosen = [ROOT / "docs/licenses/mozilla_2.txt"]
    if not chosen:
        raise SystemExit(f"{package['name']}: no license text found (it says {package['license']})")
    return [read_text(file) for file in chosen]


def read_text(file: Path) -> str:
    """A license file's text as paragraphs of a phone screen's width."""
    return read_paragraphs(file.read_text(errors="replace"))


def read_paragraphs(text: str) -> str:
    """A text with each paragraph's lines joined."""
    paragraphs = re.split(r"\n[ \t]*\n", text.replace("\r", "").replace("\f", "\n\n"))
    joined = (" ".join(paragraph.split()) for paragraph in paragraphs)
    # A heading mark at the start would make a paragraph a heading of the page.
    return "\n\n".join(paragraph.lstrip("# ") for paragraph in joined if paragraph.strip("# "))


def zlib_license() -> str:
    """zlib's license, which stands at the top of its header."""
    header = NDK / "toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/include/zlib.h"
    note = header.read_text().split("*/")[0].split("/*")[1]
    paragraphs = [" ".join(paragraph.split()) for paragraph in re.split(r"\n[ \t]*\n", note)]
    return "# zlib\n\nhttps://zlib.net\n\n" + "\n\n".join(paragraphs)


def directory_license() -> str:
    """The notices of the functions the bridge takes from Android's C library, which the NDK lists."""
    header = NDK / "toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/include/fts.h"
    berkeley = re.sub(r"(?m)^ \* ?", "", header.read_text().split("/*\n", 1)[1].split("*/")[0])
    notices = re.split(r"\n-{20,}\n", (NDK / "NOTICE").read_text(errors="replace"))
    chosen = [notice for notice in notices if re.search(ANDROID_AUTHORS, notice)]
    if len(chosen) < MINIMUM_ANDROID_NOTICES:
        raise SystemExit("the NDK's NOTICE no longer lists the authors of Android's directory functions")
    texts = "\n\n".join(read_paragraphs(text) for text in dict.fromkeys([berkeley, *chosen]))
    place = "https://android.googlesource.com/platform/bionic"
    return f"# Android's C library: walking folders and making temporary names (BSD, ISC)\n\n{place}\n\n{texts}"


def rust_license() -> str:
    """The license of Rust's own library, which every Rust program holds."""
    command = ["rustc", "--print", "sysroot"]
    sysroot = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, check=True).stdout.strip()
    text = read_text(Path(sysroot) / "share/doc/rust/licenses/MIT.txt")
    text = text.replace("Copyright (c) <year> <copyright holders>", "Copyright (c) The Rust Project Contributors")
    return f"# Rust's standard library (MIT OR Apache-2.0)\n\nhttps://github.com/rust-lang/rust\n\n{text}"


def picture_license() -> str:
    """The license of the PVRTC decoder, which stands in the note of our port of it."""
    lines = (ROOT / "ios/src/apple/graphics/pvrtc.rs").read_text().splitlines()
    note = [line.removeprefix("//!").strip() for line in lines if line.startswith("//!")]
    start = next(index for index, line in enumerate(note) if line.startswith("Ported from"))
    paragraphs = "\n".join(note[start:]).split("\n\n")
    return "# PowerVR texture decoder (MIT)\n\n" + "\n\n".join(" ".join(text.split()) for text in paragraphs)


def page() -> str:
    """The whole page, with a text shared by several libraries printed once."""
    parts = [INTRODUCTION]
    for name, place, files in OTHER_PARTS:
        parts.append("\n\n".join([f"# {name}", place, *(read_text(ROOT / file) for file in files)]))
    parts += [LIBSTDCXX, rust_license(), zlib_license(), directory_license(), picture_license(), SQLITE, ANDROID_PARTS]
    shared: dict[tuple[str, tuple[str, ...]], list[dict]] = defaultdict(list)
    for package in rust_libraries():
        if not package["name"].startswith("unicorn-engine"):
            shared[(package["license"], tuple(license_texts(package)))].append(package)
    for (terms, texts), packages in shared.items():
        names = ", ".join(f"{package['name']} {package['version']}" for package in packages)
        places = "\n".join(dict.fromkeys(package["repository"] or "https://crates.io" for package in packages))
        parts.append("\n\n".join([f"# {names} ({terms})", places, *texts]))
    parts.append("# GNU General Public License, version 2\n\n" + read_text(ROOT / "LICENSE"))
    parts.append("# GNU General Public License, version 3\n\n" + read_text(ROOT / "docs/licenses/gpl_3.txt"))
    return "\n\n".join(part.strip() for part in parts) + "\n"


def main() -> None:
    """Writes the page to the file named on the command line."""
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    text = page()
    Path(sys.argv[1]).write_text(text)
    print(f"Wrote {sys.argv[1]}: {text.count(chr(10) + '# ') + 1} parts, {len(text) // 1024} KB")


if __name__ == "__main__":
    main()
