#!/usr/bin/env python3
"""Offline iOS 6.1 SDK and IPA corpus coverage auditor for Game Bridge.

Run by developers before and after framework coverage sweeps to measure host symbol,
constant, class, and Objective-C selector coverage against Apple's iOS 6.1 SDK and
real `.ipa` game executables. Uses `tools/ios32_headers.py` and `tools/audit_ios_macho.py`.

Main parts, in order: path and core-class constants, coverage data records, host Rust
source extractor, iOS 6.1 SDK diff analyzer, `.ipa` corpus aggregator, Markdown report
formatter, and CLI entry point.

Usage: `python3 tools/audit_ios_coverage.py [--sdk] [--ipas ~/Downloads] [--out report.md]`
"""

from __future__ import annotations

import argparse
import os
import re
from collections import Counter, defaultdict
from dataclasses import dataclass, field
from pathlib import Path

import audit_ios_macho
import ios32_headers

REPO_ROOT = Path(__file__).resolve().parent.parent
IOS_SOURCE_ROOT = REPO_ROOT / "ios/src"
CXXRT_EXPORTS_PATH = REPO_ROOT / "ios/cxxrt/exports.txt"
SELECTORS_TSV_PATH = REPO_ROOT / "ios/src/iphone_32bit/objects/framework_selectors.tsv"
SDK_CONSTANTS_TSV_PATH = REPO_ROOT / "ios/src/apple/shared/sdk_constants.tsv"
DEFAULT_IPA_FOLDER = Path.home() / "Downloads"
DEFAULT_TOP_LIMIT = 40

SKIPPED_FRAMEWORK_SEGMENTS = (
    "/ApplicationServices.framework/",
    "/CoreServices.framework/",
    "/DiskArbitration.framework/",
    "/IOKit.framework/",
    "/Kernel.framework/",
)

CORE_REPORT_CLASSES = (
    "NSObject",
    "NSString",
    "NSMutableString",
    "NSAttributedString",
    "NSMutableAttributedString",
    "NSArray",
    "NSMutableArray",
    "NSDictionary",
    "NSMutableDictionary",
    "NSSet",
    "NSMutableSet",
    "NSData",
    "NSMutableData",
    "NSNumber",
    "NSValue",
    "NSBundle",
    "NSFileManager",
    "NSURL",
    "NSDate",
    "NSDateFormatter",
    "NSNumberFormatter",
    "NSCalendar",
    "NSLocale",
    "NSKeyedArchiver",
    "NSKeyedUnarchiver",
    "UIView",
    "UIWindow",
    "UIViewController",
    "UINavigationController",
    "UITabBarController",
    "UIImage",
    "UIImageView",
    "UIControl",
    "UIButton",
    "UILabel",
    "UIScrollView",
    "UITableView",
    "UICollectionView",
    "UITextField",
    "UITextView",
    "UIWebView",
    "CALayer",
    "CAAnimation",
    "AVAudioSession",
    "AVAudioPlayer",
    "AVPlayer",
    "MPMoviePlayerController",
    "GKLocalPlayer",
    "SKPaymentQueue",
)

INTERNAL_SYMBOL_PREFIXES = ("_OBJC_IVAR_$_", "_OBJC_EHTYPE_$_", "OBJC_IVAR_$_", "OBJC_EHTYPE_$_")


@dataclass
class HostCoverage:
    """Symbols, classes, and Objective-C selectors implemented by the Game Bridge iOS layer."""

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
class FrameworkSummary:
    """Counts of iOS 6.1 SDK symbols and host implementations for one Apple framework."""

    name: str
    functions: set[str] = field(default_factory=set)
    data_symbols: set[str] = field(default_factory=set)
    classes: set[str] = field(default_factory=set)
    selectors: set[str] = field(default_factory=set)


@dataclass
class SdkCatalog:
    """Parsed iOS 6.1 SDK catalog split by framework and by Objective-C class."""

    frameworks: dict[str, FrameworkSummary] = field(default_factory=dict)
    all_functions: set[str] = field(default_factory=set)
    all_data_symbols: set[str] = field(default_factory=set)
    all_classes: dict[str, str | None] = field(default_factory=dict)
    selectors_by_class: dict[str, set[str]] = field(default_factory=lambda: defaultdict(set))


@dataclass
class IpaReport:
    """Missing symbol and selector breakdown for one `.ipa` archive."""

    binary: audit_ios_macho.IpaBinaryInfo
    missing_functions: set[str] = field(default_factory=set)
    missing_weak_functions: set[str] = field(default_factory=set)
    missing_data: set[str] = field(default_factory=set)
    missing_weak_data: set[str] = field(default_factory=set)
    missing_classes: set[str] = field(default_factory=set)
    missing_selectors: set[str] = field(default_factory=set)


def collect_host_coverage() -> HostCoverage:
    """Scans `ios/src/` and generated tables for all registered host symbols and selectors."""
    coverage = HostCoverage()
    sources_by_path: dict[Path, str] = {}
    variables_by_path: dict[Path, dict[str, str]] = {}

    for root_folder, _, file_names in os.walk(IOS_SOURCE_ROOT):
        for file_name in sorted(file_names):
            if not file_name.endswith(".rs") or "_tests.rs" in file_name or file_name == "test_support.rs":
                continue
            path = Path(root_folder) / file_name
            relative_path = path.relative_to(IOS_SOURCE_ROOT).as_posix()
            if relative_path.startswith("iphone_32bit/apple/generated.rs"):
                continue
            source = _strip_test_module(path.read_text(errors="replace"))
            sources_by_path[path] = source
            variables_by_path[path] = _scan_rust_symbols_and_classes(coverage, relative_path, source)

    # Propagate class variables passed into sibling `submodule::register*(var1, ...)` helpers.
    for path, source in sources_by_path.items():
        caller_variables = variables_by_path[path]
        for match in re.finditer(
            r"\b([a-z_][a-z0-9_]*)::([a-z_][a-z0-9_]*)\(\s*([^);]+)\)",
            source,
        ):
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

    for path, source in sources_by_path.items():
        _scan_method_registrations(coverage, source, variables_by_path[path])

    if CXXRT_EXPORTS_PATH.is_file():
        for line in CXXRT_EXPORTS_PATH.read_text().splitlines():
            if not line or line.startswith("#"):
                continue
            parts = line.split()
            if len(parts) >= 2:
                if parts[0] == "D":
                    coverage.data_symbols.add(parts[1])
                else:
                    coverage.functions.add(parts[1])

    if SDK_CONSTANTS_TSV_PATH.is_file():
        for line in SDK_CONSTANTS_TSV_PATH.read_text().splitlines():
            if not line or line.startswith("#"):
                continue
            parts = line.split("\t")
            if parts and parts[0]:
                coverage.data_symbols.add(parts[0])

    # Built-in root classes and 32-bit guest C++ runtime symbols provided by `guest32-cxx`.
    coverage.classes.setdefault("NSObject", None)
    coverage.classes.setdefault("NSProxy", None)
    coverage.classes.setdefault("Protocol", "NSObject")
    coverage.functions.update({"__gxx_personality_sj0", "__objc_personality_v0", "_Unwind_SjLj_Register"})
    return coverage


def collect_sdk_catalog(sdk_path: Path = ios32_headers.DEFAULT_SDK_PATH) -> SdkCatalog:
    """Walks the local iOS 6.1 Clang AST and organizes symbols by framework and class."""
    index = ios32_headers.load_sdk_index(sdk_path)
    catalog = SdkCatalog(all_classes=dict(index.objc_classes))
    current_file = ""

    for node in index.root.get("inner", []):
        current_file = _declaration_file(node, current_file)
        framework_name = _framework_from_path(current_file)
        if not framework_name:
            continue
        summary = catalog.frameworks.setdefault(framework_name, FrameworkSummary(name=framework_name))
        kind = node.get("kind")

        if kind == "FunctionDecl":
            symbol_name = node.get("name", "")
            inner = node.get("inner", [])
            if (
                symbol_name
                and node.get("storageClass") in (None, "extern")
                and not any(child.get("kind") == "CompoundStmt" for child in inner)
            ):
                summary.functions.add(symbol_name)
                catalog.all_functions.add(symbol_name)
        elif kind == "VarDecl":
            symbol_name = node.get("name", "")
            if symbol_name and node.get("storageClass") == "extern":
                summary.data_symbols.add(symbol_name)
                catalog.all_data_symbols.add(symbol_name)
        elif kind in ("ObjCInterfaceDecl", "ObjCCategoryDecl"):
            owner = (
                node.get("name")
                if kind == "ObjCInterfaceDecl"
                else (node.get("interface", {}).get("name") or node.get("classInterface", {}).get("name"))
            )
            if owner:
                if kind == "ObjCInterfaceDecl":
                    summary.classes.add(owner)
                for child in node.get("inner", []):
                    if child.get("kind") == "ObjCMethodDecl":
                        selector = child.get("name", "")
                        if selector:
                            summary.selectors.add(selector)
                            catalog.selectors_by_class[owner].add(selector)

    return catalog


def scan_ipa_corpus(
    ipa_folder: Path,
    host: HostCoverage,
    sdk_catalog: SdkCatalog | None,
    known_sdk_selectors: set[str],
) -> list[IpaReport]:
    """Inspects every `.ipa` file in `ipa_folder` and computes missing host APIs."""
    reports: list[IpaReport] = []
    for ipa_path in sorted(ipa_folder.glob("*.ipa")):
        binary = audit_ios_macho.inspect_ipa(ipa_path)
        report = IpaReport(binary=binary)
        for symbol_name, section_name, is_lazy, is_weak in binary.imports:
            if symbol_name.startswith(INTERNAL_SYMBOL_PREFIXES):
                continue
            if symbol_name.startswith(("_OBJC_CLASS_$_", "_OBJC_METACLASS_$_", "OBJC_CLASS_$_", "OBJC_METACLASS_$_")):
                class_name = symbol_name.split("$_", 1)[1]
                if class_name not in host.classes:
                    report.missing_classes.add(class_name)
                continue

            clean_name = symbol_name[1:] if symbol_name.startswith("_") else symbol_name
            if clean_name.startswith("_Z") and binary.analyzed_slice != "arm64":
                # 32-bit C++ symbols are resolved by `ios/guest32-cxx` (different size_t mangling than arm64).
                continue
            if _is_data_import(clean_name, section_name, is_lazy, host, sdk_catalog):
                if clean_name not in host.data_symbols and clean_name not in host.functions:
                    target_set = report.missing_weak_data if is_weak else report.missing_data
                    target_set.add(clean_name)
            else:
                if clean_name not in host.functions and clean_name not in host.data_symbols:
                    target_set = report.missing_weak_functions if is_weak else report.missing_functions
                    target_set.add(clean_name)

        for selector in binary.referenced_selectors:
            if selector in known_sdk_selectors and selector not in host.all_selectors:
                report.missing_selectors.add(selector)
        reports.append(report)
    return reports


def load_known_sdk_selectors() -> set[str]:
    """Reads all iOS 6.1 framework selector names from `framework_selectors.tsv`."""
    selectors: set[str] = set()
    if not SELECTORS_TSV_PATH.is_file():
        return selectors
    for line in SELECTORS_TSV_PATH.read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        selector = line.split("\t", 1)[0].strip()
        if selector:
            selectors.add(selector)
    return selectors


def format_report(
    host: HostCoverage,
    sdk_catalog: SdkCatalog | None,
    ipa_reports: list[IpaReport],
    top_limit: int,
) -> str:
    """Formats SDK coverage tables and ranked `.ipa` corpus gaps as Markdown."""
    lines: list[str] = ["# Game Bridge iOS Coverage Audit", ""]
    lines.append(
        f"- Host static scan: **{len(host.functions)}** C functions, **{len(host.data_symbols)}** data constants, "
        f"**{len(host.classes)}** Objective-C classes, **{len(host.all_selectors)}** unique selectors."
    )
    lines.append("")

    if sdk_catalog is not None:
        lines.extend(_format_sdk_section(host, sdk_catalog))

    if ipa_reports:
        lines.extend(_format_ipa_section(ipa_reports, top_limit))

    return "\n".join(lines).rstrip() + "\n"


def _strip_test_module(source: str) -> str:
    """Removes inline `#[cfg(test)] mod ... {` blocks while keeping top-of-file declarations."""
    match = re.search(r"(?m)^\s*#\[cfg\(test\)\]\s*(?:pub\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*\{", source)
    return source[: match.start()] if match else source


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


def _scan_rust_symbols_and_classes(coverage: HostCoverage, relative_path: str, source: str) -> dict[str, str]:
    """Extracts registered functions, data symbols, and class bindings from one Rust file."""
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
    for match in re.finditer(r'\b(?:path_call|bionic)!\s*\([^"]*"([^"]+)"', source):
        coverage.functions.add(match.group(1))
    for match in re.finditer(r'\b(?:function|register_function|without_lock!)\(\s*"([^"]+)"', source):
        coverage.functions.add(match.group(1))
    for match in re.finditer(r'"([A-Za-z_][A-Za-z0-9_$]*)"\s*=>\s*fn\(', source):
        coverage.functions.add(match.group(1))

    for match in re.finditer(
        r"const\s+(?:REUSED|RENAMED|PASSTHROUGH|FUNCTIONS|GL_FUNCTIONS|OPENGL_FUNCTIONS|EXPORTS)[^=]*=\s*&\[(.*?)\];",
        source,
        re.S,
    ):
        for symbol in re.findall(r'"([A-Za-z_][A-Za-z0-9_$]*)"', match.group(1)):
            coverage.functions.add(symbol)
    if relative_path.endswith("iphone_32bit/objects/functions/mod.rs"):
        for match in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_$]*)"\s*,', source):
            coverage.functions.add(match.group(1))
    if "apple/graphics/opengl/" in relative_path:
        for match in re.finditer(r'"(gl[A-Z][A-Za-z0-9_]+)"', source):
            coverage.functions.add(match.group(1))

    for match in re.finditer(
        r"const\s+[A-Z0-9_]*(?:CONSTANT|CONSTANTS|KEYS|NOTIFICATIONS|DOMAINS|VALUES|NAMES|LEVELS|ATTRIBUTES|STRINGS)"
        r"[A-Z0-9_]*\s*:[^=]*=\s*&\[(.*?)\];",
        source,
        re.S,
    ):
        body = match.group(1)
        if "(" in body and "," in body:
            for pair in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_]*)"\s*,', body):
                coverage.data_symbols.add(pair.group(1))
        else:
            for symbol in re.findall(r'"([A-Za-z_][A-Za-z0-9_]*)"', body):
                coverage.data_symbols.add(symbol)
    for match in re.finditer(
        r"for\s+(?:&?\s*\(\s*name\s*,\s*[A-Za-z0-9_]+\s*\)|&?name)\s+in\s+&?\[(.*?)\]\s*\{(.*?)\}",
        source,
        re.S,
    ):
        if "registry.data(" in match.group(2):
            body = match.group(1)
            if "(" in body and "," in body:
                for pair in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_]*)"\s*,', body):
                    coverage.data_symbols.add(pair.group(1))
            else:
                for symbol in re.findall(r'"([A-Za-z_][A-Za-z0-9_]*)"', body):
                    coverage.data_symbols.add(symbol)
    for match in re.finditer(
        r"(?:object_constant|struct_constant(?:::<[^>]+>)?|float_constant|double_constant|"
        r'u64_constant|u32_constant|word_constant|bytes_constant)\(\s*"([^"]+)"',
        source,
    ):
        coverage.data_symbols.add(match.group(1))

    return _scan_class_definitions(coverage, source)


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


def _declaration_file(node: dict, current_file: str) -> str:
    """Returns the active header path for a Clang AST declaration node."""
    location = node.get("loc", {})
    if isinstance(location, dict):
        for key in ("file", "expansionLoc", "spellingLoc"):
            entry = location.get(key)
            if isinstance(entry, str):
                return entry
            if isinstance(entry, dict) and isinstance(entry.get("file"), str):
                return entry["file"]
    return current_file


def _framework_from_path(header_path: str) -> str | None:
    """Extracts the Apple framework name from an iOS 6.1 SDK header path."""
    if not header_path:
        return None
    if any(skipped in header_path for skipped in SKIPPED_FRAMEWORK_SEGMENTS):
        return None
    match = re.search(r"/System/Library/Frameworks/([A-Za-z0-9_]+)\.framework/", header_path)
    if match:
        return match.group(1)
    if "/usr/include/CommonCrypto/" in header_path:
        return "CommonCrypto"
    return None


def _is_data_import(
    clean_name: str,
    section_name: str,
    is_lazy: bool,
    host: HostCoverage,
    sdk_catalog: SdkCatalog | None,
) -> bool:
    """Decides whether an imported Mach-O symbol is a data constant rather than a function."""
    if is_lazy:
        return False
    if sdk_catalog is not None:
        if clean_name in sdk_catalog.all_data_symbols and clean_name not in sdk_catalog.all_functions:
            return True
        if clean_name in sdk_catalog.all_functions and clean_name not in sdk_catalog.all_data_symbols:
            return False
    if clean_name in host.data_symbols and clean_name not in host.functions:
        return True
    if clean_name in host.functions and clean_name not in host.data_symbols:
        return False
    if section_name in ("__la_symbol_ptr", "__stubs"):
        return False
    return clean_name.startswith(("k", "NS", "UI", "CA", "AV", "MP", "GK", "SK", "AD", "CL", "CM", "SC", "Sec")) and (
        clean_name.endswith(("Key", "Name", "Notification", "Domain", "Mode", "Type", "String", "Constant"))
        or clean_name.startswith("k")
    )


def _format_sdk_section(host: HostCoverage, sdk_catalog: SdkCatalog) -> list[str]:
    """Formats the per-framework and per-core-class iOS 6.1 SDK coverage tables."""
    lines: list[str] = ["## iOS 6.1 SDK Framework Coverage", ""]
    lines.append("| Framework | C Functions | Data Constants | ObjC Classes | Selectors |")
    lines.append("|---|---:|---:|---:|---:|")

    total_funcs = total_funcs_hit = 0
    total_data = total_data_hit = 0
    total_classes = total_classes_hit = 0

    for framework_name in sorted(sdk_catalog.frameworks):
        summary = sdk_catalog.frameworks[framework_name]
        func_hit = len(summary.functions & host.functions)
        data_hit = len(summary.data_symbols & host.data_symbols)
        class_hit = len(summary.classes & set(host.classes))
        selector_hit = len(summary.selectors & host.all_selectors)
        total_funcs += len(summary.functions)
        total_funcs_hit += func_hit
        total_data += len(summary.data_symbols)
        total_data_hit += data_hit
        total_classes += len(summary.classes)
        total_classes_hit += class_hit
        lines.append(
            f"| {framework_name} | {_ratio(func_hit, len(summary.functions))} | "
            f"{_ratio(data_hit, len(summary.data_symbols))} | {_ratio(class_hit, len(summary.classes))} | "
            f"{_ratio(selector_hit, len(summary.selectors))} |"
        )

    lines.append(
        f"| **Total** | **{_ratio(total_funcs_hit, total_funcs)}** | "
        f"**{_ratio(total_data_hit, total_data)}** | **{_ratio(total_classes_hit, total_classes)}** | — |"
    )
    lines.append("")
    lines.append("## Core Objective-C Class Selector Coverage")
    lines.append("")
    lines.append("| Class | Implemented / SDK Selectors | Top Missing Selectors (sample) |")
    lines.append("|---|---:|---|")

    for class_name in CORE_REPORT_CLASSES:
        sdk_selectors = sdk_catalog.selectors_by_class.get(class_name, set())
        if not sdk_selectors:
            continue
        implemented = host.effective_selectors(class_name)
        hit = len(sdk_selectors & implemented)
        missing_sample = sorted(sdk_selectors - implemented)[:5]
        sample_text = ", ".join(f"`{name}`" for name in missing_sample) if missing_sample else "—"
        lines.append(f"| `{class_name}` | {_ratio(hit, len(sdk_selectors))} | {sample_text} |")

    lines.append("")
    return lines


def _format_ipa_section(ipa_reports: list[IpaReport], top_limit: int) -> list[str]:
    """Formats per-game metadata and ranked missing imports/selectors across `.ipa` archives."""
    lines: list[str] = [f"## IPA Corpus Summary ({len(ipa_reports)} archives)", ""]
    lines.append(
        "| IPA | Slices | MinOS / SDK | Flags | Missing Funcs (req/weak) "
        "| Missing Data (req/weak) | Missing Classes | Missing SDK Selectors |"
    )
    lines.append("|---|---|---|---|---:|---:|---:|---:|")

    function_games: dict[str, list[str]] = defaultdict(list)
    weak_function_games: dict[str, list[str]] = defaultdict(list)
    data_games: dict[str, list[str]] = defaultdict(list)
    class_games: dict[str, list[str]] = defaultdict(list)
    selector_games: dict[str, list[str]] = defaultdict(list)

    for report in ipa_reports:
        binary = report.binary
        short_name = binary.executable or binary.file_name
        flags = []
        if binary.encrypted:
            flags.append("ENCRYPTED")
        if binary.uses_swift:
            flags.append("Swift")
        if binary.error_message:
            flags.append(f"ERR: {binary.error_message}")
        flag_text = ", ".join(flags) or "ok"
        slices_text = ",".join(binary.slices) or "?"
        os_sdk = f"{binary.minimum_os or '?'} / {binary.sdk_name or '?'}"
        lines.append(
            f"| {short_name} (`{binary.analyzed_slice}`) | {slices_text} | {os_sdk} | {flag_text} | "
            f"{len(report.missing_functions)}/{len(report.missing_weak_functions)} | "
            f"{len(report.missing_data)}/{len(report.missing_weak_data)} | "
            f"{len(report.missing_classes)} | {len(report.missing_selectors)} |"
        )
        for name in report.missing_functions:
            function_games[name].append(short_name)
        for name in report.missing_weak_functions:
            weak_function_games[name].append(short_name)
        for name in report.missing_data | report.missing_weak_data:
            data_games[name].append(short_name)
        for name in report.missing_classes:
            class_games[name].append(short_name)
        for name in report.missing_selectors:
            selector_games[name].append(short_name)

    lines.append("")
    lines.extend(_format_ranked_table("Top Missing Required C Functions", function_games, top_limit))
    lines.extend(_format_ranked_table("Top Missing Weak C Functions", weak_function_games, top_limit))
    lines.extend(_format_ranked_table("Top Missing Data Constants", data_games, top_limit))
    lines.extend(_format_ranked_table("Top Missing Objective-C Classes", class_games, top_limit))
    lines.extend(_format_ranked_table("Top Missing SDK Objective-C Selectors", selector_games, top_limit))
    return lines


def _format_ranked_table(title: str, symbol_to_games: dict[str, list[str]], top_limit: int) -> list[str]:
    """Formats a ranked Markdown table of symbols ordered by game frequency."""
    lines = [f"### {title} ({len(symbol_to_games)} unique)", ""]
    if not symbol_to_games:
        lines.append("_None._")
        lines.append("")
        return lines
    counts = Counter({name: len(games) for name, games in symbol_to_games.items()})
    lines.append("| Symbol | Games | Example Games |")
    lines.append("|---|---:|---|")
    for symbol_name, count in sorted(counts.items(), key=lambda item: (-item[1], item[0]))[:top_limit]:
        examples = ", ".join(sorted(set(symbol_to_games[symbol_name]))[:4])
        lines.append(f"| `{symbol_name}` | {count} | {examples} |")
    lines.append("")
    return lines


def _ratio(hit: int, total: int) -> str:
    """Formats `hit/total (pct%)` safely when `total == 0`."""
    if total == 0:
        return "0/0 (—)"
    percent = (hit * 100.0) / total
    return f"{hit}/{total} ({percent:.1f}%)"


def main() -> None:
    """Parses CLI flags, runs SDK and/or `.ipa` coverage audits, and prints or saves the report."""
    parser = argparse.ArgumentParser(description="Audit Game Bridge iOS 6.1 SDK and IPA corpus coverage.")
    parser.add_argument("--sdk", action="store_true", help="Compute iOS 6.1 SDK coverage per framework and core class.")
    parser.add_argument("--ipas", type=Path, default=None, help="Directory of `.ipa` archives to scan.")
    parser.add_argument("--top", type=int, default=DEFAULT_TOP_LIMIT, help="Number of ranked gaps per category.")
    parser.add_argument("--out", type=Path, default=None, help="Optional Markdown file path to write the report.")
    arguments = parser.parse_args()

    run_sdk = arguments.sdk or arguments.ipas is None
    ipa_folder = arguments.ipas if arguments.ipas is not None else (DEFAULT_IPA_FOLDER if not arguments.sdk else None)

    host = collect_host_coverage()
    sdk_catalog = collect_sdk_catalog() if run_sdk else None
    ipa_reports: list[IpaReport] = []
    if ipa_folder is not None and ipa_folder.is_dir():
        known_selectors = load_known_sdk_selectors()
        ipa_reports = scan_ipa_corpus(ipa_folder, host, sdk_catalog, known_selectors)

    report_text = format_report(host, sdk_catalog, ipa_reports, arguments.top)
    if arguments.out is not None:
        arguments.out.parent.mkdir(parents=True, exist_ok=True)
        arguments.out.write_text(report_text)
        print(f"Wrote audit report to {arguments.out} ({len(report_text)} bytes)")
    else:
        print(report_text)


if __name__ == "__main__":
    main()
