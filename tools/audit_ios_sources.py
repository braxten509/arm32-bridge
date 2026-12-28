#!/usr/bin/env python3
"""Rust source and generated-table scanner for `tools/audit_ios_coverage.py`.

Used by `tools/audit_ios_coverage.py` to collect separate 64-bit host and 32-bit guest
symbol, data constant, Objective-C class, and selector sets from `ios/src/` and shared
runtime tables. Uses only the Python standard library.

Main parts, in order: repository paths and dynamic export tables, `HostCoverage` and
`Guest32Coverage` records, public `collect_coverage`, and private Rust/table scanners.
"""

from __future__ import annotations

import os
import re
import sys
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
IOS_SOURCE_ROOT = REPO_ROOT / "ios/src"
GLES_GENERATED_PATH = REPO_ROOT / "src/android/system_calls/gles_generated.rs"
IOS32_GENERATED_PATH = REPO_ROOT / "ios/src/iphone_32bit/apple/generated.rs"
CXXRT_EXPORTS_PATH = REPO_ROOT / "ios/cxxrt/exports.txt"
LIBCXX64_RUNTIME_EXPORTS_PATH = REPO_ROOT / "ios/libcxx64/runtime_exports.txt"
# libc++'s own names are listed by `ios/libcxx64/build.sh` inside Cargo's output folders, with and without
# a target triple.
CARGO_TARGET_ROOT = Path(os.environ.get("CARGO_TARGET_DIR") or REPO_ROOT / "target")
LIBCXX64_BUILT_EXPORTS_PATTERNS = (
    "*/build/gamebridge-base-*/out/cxxrt/libcxx64/exports.txt",
    "*/*/build/gamebridge-base-*/out/cxxrt/libcxx64/exports.txt",
)
SDK_CONSTANTS_TSV_PATH = REPO_ROOT / "ios/src/apple/shared/sdk_constants.tsv"

ZLIB_EXPORTS = frozenset(
    {
        "adler32",
        "adler32_combine",
        "compress",
        "compress2",
        "compressBound",
        "crc32",
        "crc32_combine",
        "deflate",
        "deflateBound",
        "deflateCopy",
        "deflateEnd",
        "deflateInit2_",
        "deflateInit_",
        "deflateParams",
        "deflatePrime",
        "deflateReset",
        "deflateSetDictionary",
        "deflateSetHeader",
        "deflateTune",
        "get_crc_table",
        "gzclose",
        "gzdopen",
        "gzeof",
        "gzerror",
        "gzflush",
        "gzgetc",
        "gzgets",
        "gzopen",
        "gzprintf",
        "gzputc",
        "gzputs",
        "gzread",
        "gzrewind",
        "gzseek",
        "gztell",
        "gzungetc",
        "gzwrite",
        "inflate",
        "inflateBack",
        "inflateBackEnd",
        "inflateBackInit_",
        "inflateCopy",
        "inflateEnd",
        "inflateGetHeader",
        "inflateInit2_",
        "inflateInit_",
        "inflateMark",
        "inflatePrime",
        "inflateReset",
        "inflateReset2",
        "inflateSetDictionary",
        "inflateSync",
        "inflateSyncPoint",
        "uncompress",
        "zError",
        "zlibCompileFlags",
        "zlibVersion",
    }
)

GUEST32_CXX_BUILTINS = frozenset(
    {
        "__gxx_personality_sj0",
        "__objc_personality_v0",
        "_Unwind_SjLj_Register",
        "_Unwind_SjLj_Unregister",
        "_Unwind_SjLj_Resume",
        "_Unwind_Resume",
        "__cxa_allocate_exception",
        "__cxa_atexit",
        "__cxa_begin_catch",
        "__cxa_end_catch",
        "__cxa_finalize",
        "__cxa_free_exception",
        "__cxa_guard_abort",
        "__cxa_guard_acquire",
        "__cxa_guard_release",
        "__cxa_pure_virtual",
        "__cxa_rethrow",
        "__cxa_throw",
    }
)


@dataclass
class HostCoverage:
    """Symbols, classes, and Objective-C selectors implemented by the 64-bit iOS host layer."""

    functions: set[str] = field(default_factory=set)
    data_symbols: set[str] = field(default_factory=set)
    classes: dict[str, str | None] = field(default_factory=dict)
    selectors_by_class: dict[str, set[str]] = field(default_factory=lambda: defaultdict(set))
    all_selectors: set[str] = field(default_factory=set)

    def effective_selectors(self, class_name: str) -> set[str]:
        """Returns selectors implemented directly on `class_name` or inherited from superclasses."""
        collected: set[str] = set()
        current: str | None = class_name
        visited: set[str] = set()
        while current and current not in visited:
            visited.add(current)
            collected.update(self.selectors_by_class.get(current, ()))
            current = self.classes.get(current)
        return collected


@dataclass
class Guest32Coverage:
    """C functions and data constants actively bridged for 32-bit (`armv7`) iOS binaries."""

    functions: set[str] = field(default_factory=set)
    data_symbols: set[str] = field(default_factory=set)


def collect_coverage() -> tuple[HostCoverage, Guest32Coverage]:
    """Scans `ios/src/` and generated tables separately for 64-bit host and 32-bit guest APIs."""
    host = HostCoverage()
    guest32 = Guest32Coverage()
    host_sources: dict[Path, str] = {}
    host_variables: dict[Path, dict[str, str]] = {}

    for root_folder, _, file_names in os.walk(IOS_SOURCE_ROOT):
        for file_name in sorted(file_names):
            if not file_name.endswith(".rs") or "_tests.rs" in file_name or file_name == "test_support.rs":
                continue
            path = Path(root_folder) / file_name
            relative_path = path.relative_to(IOS_SOURCE_ROOT).as_posix()
            if relative_path == "iphone_32bit/apple/generated.rs":
                continue
            source = _strip_test_module(path.read_text(errors="replace"))
            if relative_path.startswith("iphone_32bit/"):
                _scan_guest32_symbols(guest32, relative_path, source)
            else:
                host_sources[path] = source
                host_variables[path] = _scan_host_symbols_and_classes(host, relative_path, source)

    _propagate_class_variables(host_sources, host_variables)
    for path, source in host_sources.items():
        _scan_method_registrations(host, source, host_variables[path])

    _load_host_tables(host)
    _load_shared_runtime_exports(host, guest32)
    _load_generated_guest32_wrappers(host, guest32)
    return host, guest32


def _strip_test_module(source: str) -> str:
    """Removes inline `#[cfg(feature = "own_tests")] mod ... {` blocks while keeping top-of-file declarations."""
    marks = r"(?m)^\s*#\[cfg\((?:test|feature = \"own_tests\")\)\]\s*"
    match = re.search(marks + r"(?:pub\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*\{", source)
    return source[: match.start()] if match else source


def _propagate_class_variables(
    sources_by_path: dict[Path, str],
    variables_by_path: dict[Path, dict[str, str]],
) -> None:
    """Propagates class variables passed into sibling `submodule::register*(var1, ...)` helpers."""
    for path, source in sources_by_path.items():
        caller_variables = variables_by_path[path]
        for match in re.finditer(r"\b([a-z_][a-z0-9_]*)::([a-z_][a-z0-9_]*)\(\s*([^);]+)\)", source):
            submodule_name, function_name, argument_list = match.group(1), match.group(2), match.group(3)
            target_path = _resolve_sibling_module(path, submodule_name)
            if target_path is None or target_path not in sources_by_path:
                continue
            resolved_classes = [caller_variables.get(part.strip()) for part in argument_list.split(",")]
            if not any(resolved_classes):
                continue
            parameter_names = _extract_function_parameters(sources_by_path[target_path], function_name)
            for parameter_name, class_name in zip(parameter_names, resolved_classes, strict=False):
                if class_name:
                    variables_by_path[target_path].setdefault(parameter_name, class_name)


def _resolve_sibling_module(caller_path: Path, submodule_name: str) -> Path | None:
    """Finds the sibling `.rs` file for `submodule_name` referenced from `caller_path`."""
    folder = caller_path.parent
    direct = folder / f"{submodule_name}.rs"
    if direct.is_file():
        return direct
    nested = folder / submodule_name / "mod.rs"
    if nested.is_file():
        return nested
    return None


def _extract_function_parameters(source: str, function_name: str) -> list[str]:
    """Returns parameter names declared on `fn <function_name>(...)` in `source`."""
    match = re.search(rf"\bfn\s+{re.escape(function_name)}\s*\(([^)]*)\)", source, re.S)
    if not match:
        return []
    names: list[str] = []
    for piece in match.group(1).split(","):
        cleaned = piece.strip()
        if not cleaned or ":" not in cleaned:
            continue
        parameter_name = cleaned.split(":", 1)[0].strip().removeprefix("mut ").strip()
        names.append(parameter_name)
    return names


def _scan_host_symbols_and_classes(coverage: HostCoverage, relative_path: str, source: str) -> dict[str, str]:
    """Extracts 64-bit host functions, data symbols, and Objective-C class bindings."""
    for match in re.finditer(r'\bregistry\.function\(\s*"([^"]+)"', source):
        coverage.functions.add(match.group(1))
    for match in re.finditer(r'\bregistry\.data\(\s*"([^"]+)"', source):
        coverage.data_symbols.add(match.group(1))

    for macro_name in ("same", "wide", "host", "passthrough", "register_same"):
        for match in re.finditer(rf"\b{macro_name}!\s*\((.*?)\);", source, re.S):
            for identifier in re.findall(r"\b([A-Za-z_][A-Za-z0-9_]*)\b", match.group(1)):
                coverage.functions.add(identifier)
    for match in re.finditer(r"\bin_guest_ctype!\s*\((.*?)\);", source, re.S):
        for identifier in re.findall(r"\b([A-Za-z_][A-Za-z0-9_]*)\s*\(", match.group(1)):
            coverage.functions.add(identifier)
    for match in re.finditer(r"\brefused_mach_calls!\s*\((.*?)\);", source, re.S):
        for symbol in re.findall(r'"([A-Za-z_][A-Za-z0-9_]*)"', match.group(1)):
            coverage.functions.add(symbol)
    for match in re.finditer(r'\bpath_call!\s*\([^"]*"([^"]+)"', source):
        coverage.functions.add(match.group(1))
    for match in re.finditer(r'\bwithout_lock!\(\s*"([^"]+)"', source):
        coverage.functions.add(match.group(1))

    if "apple/graphics/opengl/" in relative_path:
        for match in re.finditer(r'"(gl[A-Z][A-Za-z0-9_]+)"', source):
            coverage.functions.add(match.group(1))

    for match in re.finditer(
        r"for\s+&?\(\s*name\s*,\s*[A-Za-z0-9_]+\s*\)\s+in\s+&?\[(.*?)\]\s*\{(.*?)\}",
        source,
        re.S,
    ):
        if "registry.function(" in match.group(2):
            for pair in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_$]*)"\s*,', match.group(1)):
                coverage.functions.add(pair.group(1))
    for match in re.finditer(
        r"const\s+[A-Z0-9_]*(?:FUNCTIONS|ENTRIES|EXPORTS|CALLS)[A-Z0-9_]*\s*:[^=]*=\s*&\[(.*?)\];",
        source,
        re.S,
    ):
        if "registry.function(" in source:
            for pair in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_$]*)"\s*,', match.group(1)):
                coverage.functions.add(pair.group(1))
    if "registry.function(" in source and "fn functions()" in source:
        for pair in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_$]*)"\s*,\s*[A-Za-z0-9_:]+\s+as\s+usize\s*\)', source):
            coverage.functions.add(pair.group(1))

    for match in re.finditer(
        r"const\s+[A-Z0-9_]*(?:CONSTANT|CONSTANTS|KEYS|NOTIFICATIONS|DOMAINS|VALUES|NAMES|LEVELS|ATTRIBUTES|STRINGS)"
        r"[A-Z0-9_]*\s*:[^=]*=\s*&\[(.*?)\];",
        source,
        re.S,
    ):
        _extract_symbol_list(coverage.data_symbols, match.group(1))
    for match in re.finditer(
        r"for\s+(?:&?\s*\(\s*name\s*,\s*[A-Za-z0-9_]+\s*\)|&?name)\s+in\s+&?\[(.*?)\]\s*\{(.*?)\}",
        source,
        re.S,
    ):
        if "registry.data(" in match.group(2):
            _extract_symbol_list(coverage.data_symbols, match.group(1))

    return _scan_class_definitions(coverage, source)


def _scan_guest32_symbols(guest32: Guest32Coverage, relative_path: str, source: str) -> None:
    """Extracts handwritten 32-bit guest functions and data constants from `ios/src/iphone_32bit/`."""
    for match in re.finditer(r'\b(?:function|register_function)\(\s*"([^"]+)"', source):
        guest32.functions.add(match.group(1))
    for match in re.finditer(r'"([A-Za-z_][A-Za-z0-9_$]*)"\s*=>\s*fn\(', source):
        guest32.functions.add(match.group(1))
    for match in re.finditer(
        r'\b(?:data|data_words|data_bytes|data_pointer_to_cstring|register_cell)\(\s*"([^"]+)"', source
    ):
        guest32.data_symbols.add(match.group(1))
    for match in re.finditer(
        r"(?:object_constant|struct_constant(?:::<[^>]+>)?|float_constant|double_constant|"
        r'u64_constant|u32_constant|word_constant|bytes_constant)\(\s*"([^"]+)"',
        source,
    ):
        guest32.data_symbols.add(match.group(1))
    for match in re.finditer(
        r"const\s+(?:REUSED|RENAMED|PASSTHROUGH|FUNCTIONS|HOST_FUNCTIONS|WRAPPED|WITHOUT_LOCALE|"
        r"WIDE_CLASS|EXPORTS|ALIASES|UNIX2003_ALIASES)[A-Z0-9_]*[^=]*=\s*&\[(.*?)\];",
        source,
        re.S,
    ):
        _extract_symbol_list(guest32.functions, match.group(1))
    for match in re.finditer(
        r"const\s+[A-Z0-9_]*(?:CONSTANT|CONSTANTS|KEYS|NOTIFICATIONS|DOMAINS|VALUES|NAMES|LEVELS)[A-Z0-9_]*\s*:"
        r"[^=]*=\s*&\[(.*?)\];",
        source,
        re.S,
    ):
        _extract_symbol_list(guest32.data_symbols, match.group(1))
    for match in re.finditer(r"for\s+&?(?:\(\s*(?:name|symbol)\s*,|(?:name|symbol)\b)[^\{]*\{(.*?)\}", source, re.S):
        header = match.group(0).split("{", 1)[0]
        body = match.group(1)
        if "function(" in body:
            _extract_symbol_list(guest32.functions, header)
        if any(
            token in body
            for token in (
                "data(",
                "data_words(",
                "data_bytes(",
                "object_constant(",
                "struct_constant",
                "bytes_constant(",
                "float_constant(",
                "double_constant(",
                "u32_constant(",
                "u64_constant(",
                "word_constant(",
            )
        ):
            _extract_symbol_list(guest32.data_symbols, header)
    if "animation::CONSTANT_NAMES" in source:
        animation_path = IOS_SOURCE_ROOT / "apple/graphics/animation/constants.rs"
        if animation_path.is_file():
            animation_match = re.search(
                r"pub const CONSTANT_NAMES:\s*&\[&str\]\s*=\s*&\[(.*?)\];",
                animation_path.read_text(errors="replace"),
                re.S,
            )
            if animation_match:
                _extract_symbol_list(guest32.data_symbols, animation_match.group(1))
    if relative_path.endswith("iphone_32bit/objects/functions/mod.rs"):
        for match in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_$]*)"\s*,', source):
            guest32.functions.add(match.group(1))


def _extract_symbol_list(target: set[str], body: str) -> None:
    """Adds string symbol names from a Rust slice literal of names or `(name, value)` pairs."""
    uncommented = re.sub(r"//.*", "", body)
    if "(" in uncommented and "," in uncommented:
        for pair in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_$]*)"\s*,', uncommented):
            target.add(pair.group(1))
    else:
        for symbol in re.findall(r'"([A-Za-z_][A-Za-z0-9_$]*)"', uncommented):
            target.add(symbol)


def _load_host_tables(host: HostCoverage) -> None:
    """Adds C++ runtime exports, generated SDK constants, and built-in root classes to `host`."""
    export_lists = [CXXRT_EXPORTS_PATH, LIBCXX64_RUNTIME_EXPORTS_PATH]
    built = [path for pattern in LIBCXX64_BUILT_EXPORTS_PATTERNS for path in CARGO_TARGET_ROOT.glob(pattern)]
    if built:
        export_lists.append(max(built, key=lambda path: path.stat().st_mtime))
    else:
        print("note: libc++'s names are not counted until gamebridge-base has been built", file=sys.stderr)
    for export_list in export_lists:
        if not export_list.is_file():
            continue
        for line in export_list.read_text().splitlines():
            if not line or line.startswith("#"):
                continue
            parts = line.split()
            if len(parts) >= 2:
                if parts[0] == "D":
                    host.data_symbols.add(parts[1])
                else:
                    host.functions.add(parts[1])

    if SDK_CONSTANTS_TSV_PATH.is_file():
        for line in SDK_CONSTANTS_TSV_PATH.read_text().splitlines():
            if not line or line.startswith("#"):
                continue
            parts = line.split("\t")
            if parts and parts[0]:
                host.data_symbols.add(parts[0])

    host.classes.setdefault("NSObject", None)
    host.classes.setdefault("NSProxy", None)
    host.classes.setdefault("Protocol", "NSObject")


def _load_shared_runtime_exports(host: HostCoverage, guest32: Guest32Coverage) -> None:
    """Adds GLES, zlib, and 32-bit C++ runtime symbols loaded dynamically by both ABIs."""
    if GLES_GENERATED_PATH.is_file():
        gles_text = GLES_GENERATED_PATH.read_text(errors="replace")
        for match in re.finditer(r'"(gl[A-Z][A-Za-z0-9_]+)"\s*=>\s*handler!', gles_text):
            symbol = match.group(1)
            host.functions.add(symbol)
            guest32.functions.add(symbol)
    for symbol in list(host.functions):
        if symbol.startswith("gl") and len(symbol) > 2 and symbol[2].isupper():
            guest32.functions.add(symbol)

    host.functions.update(ZLIB_EXPORTS)
    guest32.functions.update(ZLIB_EXPORTS)
    guest32.functions.update(GUEST32_CXX_BUILTINS)


def _load_generated_guest32_wrappers(host: HostCoverage, guest32: Guest32Coverage) -> None:
    """Adds every `iphone_32bit/apple/generated.rs` bridge whose host symbol is present."""
    if not IOS32_GENERATED_PATH.is_file():
        return
    generated_source = IOS32_GENERATED_PATH.read_text(errors="replace")
    for match in re.finditer(r'"([A-Za-z_][A-Za-z0-9_$]*)"\s*=>\s*fn\(', generated_source):
        symbol = match.group(1)
        if symbol in host.functions:
            guest32.functions.add(symbol)
    constants_split = generated_source.split("fn register_constants()", 1)
    if len(constants_split) == 2:
        for symbol in re.findall(r'"([A-Za-z_][A-Za-z0-9_]*)"', constants_split[1]):
            if symbol in host.data_symbols:
                guest32.data_symbols.add(symbol)


def _scan_class_definitions(coverage: HostCoverage, source: str) -> dict[str, str]:
    """Extracts `define_class`, `view_class`, and `class_named` bindings from Rust source."""
    variable_to_class: dict[str, str] = {}
    for match in re.finditer(
        r"(?:let\s+(?:mut\s+)?(?P<variable>[A-Za-z_][A-Za-z0-9_]*)\s*=\s*)?"
        r'(?:[A-Za-z0-9_():.]+\.)?define_class\(\s*"(?P<name>[^"]+)"\s*,\s*(?:"(?P<parent>[^"]*)"|0)',
        source,
    ):
        class_name = match.group("name")
        coverage.classes[class_name] = match.group("parent") or None
        if match.group("variable"):
            variable_to_class[match.group("variable")] = class_name
    for match in re.finditer(
        r"(?:let\s+(?:mut\s+)?(?P<variable>[A-Za-z_][A-Za-z0-9_]*)\s*=\s*)?"
        r'view_class\(\s*"(?P<name>[^"]+)"\s*,\s*"(?P<parent>[^"]*)"',
        source,
    ):
        class_name = match.group("name")
        coverage.classes[class_name] = match.group("parent") or "UIView"
        if match.group("variable"):
            variable_to_class[match.group("variable")] = class_name
    for match in re.finditer(
        r"let\s+(?:mut\s+)?(?P<variable>[A-Za-z_][A-Za-z0-9_]*)\s*=\s*"
        r'(?:[A-Za-z0-9_:]+::)?class_named\(\s*"(?P<name>[^"]+)"\s*\)',
        source,
    ):
        variable_to_class[match.group("variable")] = match.group("name")
    return variable_to_class


def _scan_method_registrations(
    coverage: HostCoverage,
    source: str,
    variable_to_class: dict[str, str],
) -> None:
    """Extracts selectors from `methods(...)`, `class_methods(...)`, and named-color macros."""
    for match in re.finditer(
        r'\b(?:class_)?methods\(\s*(?:(?P<variable>[A-Za-z_][A-Za-z0-9_]*)|class_named\(\s*"(?P<inline>[^"]+)"\s*\))'
        r"\s*,\s*&\[(.*?)\]\s*,?\s*\)",
        source,
        re.S,
    ):
        class_name = match.group("inline") or variable_to_class.get(match.group("variable") or "")
        for selector_match in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_:]*)"\s*,', match.group(3)):
            selector = selector_match.group(1)
            coverage.all_selectors.add(selector)
            if class_name:
                coverage.selectors_by_class[class_name].add(selector)

    for match in re.finditer(r"\bnamed_colors!\s*\{(.*?)\}", source, re.S):
        for selector in re.findall(r'"([A-Za-z_][A-Za-z0-9_:]*)"', match.group(1)):
            coverage.all_selectors.add(selector)
            coverage.selectors_by_class["UIColor"].add(selector)

    for match in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_:]*)"\s*,\s*[A-Za-z0-9_:]+\s+as\s+usize\s*\)', source):
        coverage.all_selectors.add(match.group(1))
