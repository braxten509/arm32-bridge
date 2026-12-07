#!/usr/bin/env python3
"""Offline iOS 6.1 SDK and IPA corpus coverage auditor for Game Bridge.

Run by developers before and after framework coverage sweeps to measure 64-bit host
and 32-bit guest symbol, constant, class, and Objective-C selector coverage against
Apple's iOS 6.1 SDK and real `.ipa` game executables. Uses `tools/ios32_headers.py`,
`tools/audit_ios_macho.py`, `tools/audit_ios_sources.py`, and `tools/audit_ios_report.py`.

Main parts, in order: path constants, SDK and IPA report records, iOS 6.1 SDK diff
analyzer, `.ipa` corpus aggregator, and CLI entry point.

Usage: `python3 tools/audit_ios_coverage.py [--sdk] [--ipas ~/Downloads] [--out report.md]`
"""

from __future__ import annotations

import argparse
import re
from collections import defaultdict
from dataclasses import dataclass, field
from pathlib import Path

import audit_ios_macho
import audit_ios_report
import audit_ios_sources
import ios32_headers
from audit_ios_sources import Guest32Coverage, HostCoverage

REPO_ROOT = Path(__file__).resolve().parent.parent
SELECTORS_TSV_PATH = REPO_ROOT / "ios/src/iphone_32bit/objects/framework_selectors.tsv"
DEFAULT_IPA_FOLDER = Path.home() / "Downloads"
DEFAULT_TOP_LIMIT = 40

SKIPPED_FRAMEWORK_SEGMENTS = (
    "/ApplicationServices.framework/",
    "/CoreServices.framework/",
    "/DiskArbitration.framework/",
    "/IOKit.framework/",
    "/Kernel.framework/",
)

INTERNAL_SYMBOL_PREFIXES = ("_OBJC_IVAR_$_", "_OBJC_EHTYPE_$_", "OBJC_IVAR_$_", "OBJC_EHTYPE_$_")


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
    guest32: Guest32Coverage,
    sdk_catalog: SdkCatalog | None,
    known_sdk_selectors: set[str],
) -> list[IpaReport]:
    """Inspects every `.ipa` file in `ipa_folder` against its matching 64-bit or 32-bit table."""
    reports: list[IpaReport] = []
    for ipa_path in sorted(ipa_folder.glob("*.ipa")):
        binary = audit_ios_macho.inspect_ipa(ipa_path)
        report = IpaReport(binary=binary)
        if binary.error_message:
            reports.append(report)
            continue

        is_64 = binary.analyzed_slice == "arm64"
        available_functions = host.functions if is_64 else guest32.functions
        available_data = host.data_symbols if is_64 else guest32.data_symbols

        for symbol_name, section_name, is_lazy, is_weak in binary.imports:
            if symbol_name.startswith(INTERNAL_SYMBOL_PREFIXES):
                continue
            if symbol_name.startswith(("_OBJC_CLASS_$_", "_OBJC_METACLASS_$_", "OBJC_CLASS_$_", "OBJC_METACLASS_$_")):
                class_name = symbol_name.split("$_", 1)[1]
                if class_name not in host.classes:
                    report.missing_classes.add(class_name)
                continue

            clean_name = symbol_name[1:] if symbol_name.startswith("_") else symbol_name
            if clean_name.startswith("_Z") and not is_64:
                # 32-bit C++ symbols are resolved by `ios/guest32-cxx`.
                continue
            if _is_data_import(clean_name, section_name, is_lazy, available_functions, available_data, sdk_catalog):
                if clean_name not in available_data and clean_name not in available_functions:
                    target_set = report.missing_weak_data if is_weak else report.missing_data
                    target_set.add(clean_name)
            else:
                if clean_name not in available_functions and clean_name not in available_data:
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
    available_functions: set[str],
    available_data: set[str],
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
    if clean_name in available_data and clean_name not in available_functions:
        return True
    if clean_name in available_functions and clean_name not in available_data:
        return False
    if section_name in ("__la_symbol_ptr", "__stubs"):
        return False
    return clean_name.startswith(("k", "NS", "UI", "CA", "AV", "MP", "GK", "SK", "AD", "CL", "CM", "SC", "Sec")) and (
        clean_name.endswith(("Key", "Name", "Notification", "Domain", "Mode", "Type", "String", "Constant"))
        or clean_name.startswith("k")
    )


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

    host, guest32 = audit_ios_sources.collect_coverage()
    sdk_catalog = collect_sdk_catalog() if run_sdk else None
    ipa_reports: list[IpaReport] = []
    if ipa_folder is not None and ipa_folder.is_dir():
        known_selectors = load_known_sdk_selectors()
        ipa_reports = scan_ipa_corpus(ipa_folder, host, guest32, sdk_catalog, known_selectors)

    report_text = audit_ios_report.format_report(host, guest32, sdk_catalog, ipa_reports, arguments.top)
    if arguments.out is not None:
        arguments.out.parent.mkdir(parents=True, exist_ok=True)
        arguments.out.write_text(report_text)
        print(f"Wrote audit report to {arguments.out} ({len(report_text)} bytes)")
    else:
        print(report_text)


if __name__ == "__main__":
    main()
