#!/usr/bin/env python3
"""Markdown report formatting helpers for `tools/audit_ios_coverage.py`.

Used by `tools/audit_ios_coverage.py` to render per-framework iOS 6.1 SDK tables (split
between 64-bit host symbols and 32-bit guest bridges), core Objective-C class selector
tables, and ranked `.ipa` corpus gap summaries. Uses only the Python standard library.

Main parts, in order: core-class table list, public `format_report`, and private SDK,
IPA corpus, ranked-symbol, and percentage formatting helpers.
"""

from __future__ import annotations

from collections import Counter, defaultdict
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from audit_ios_coverage import Guest32Coverage, HostCoverage, IpaReport, SdkCatalog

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

SAMPLE_MISSING_LIMIT = 5
EXAMPLE_GAMES_LIMIT = 4


def format_report(
    host: HostCoverage,
    guest32: Guest32Coverage,
    sdk_catalog: SdkCatalog | None,
    ipa_reports: list[IpaReport],
    top_limit: int,
) -> str:
    """Formats SDK coverage tables and ranked `.ipa` corpus gaps as Markdown."""
    lines: list[str] = ["# Game Bridge iOS Coverage Audit", ""]
    lines.append(
        f"- 64-bit host scan: **{len(host.functions)}** C functions, **{len(host.data_symbols)}** data constants, "
        f"**{len(host.classes)}** Objective-C classes, **{len(host.all_selectors)}** unique selectors."
    )
    lines.append(
        f"- 32-bit guest scan: **{len(guest32.functions)}** C functions, "
        f"**{len(guest32.data_symbols)}** data constants "
        "(sharing Objective-C classes and selectors across the bridge)."
    )
    lines.append("")

    if sdk_catalog is not None:
        lines.extend(_format_sdk_section(host, guest32, sdk_catalog))

    if ipa_reports:
        lines.extend(_format_ipa_section(ipa_reports, top_limit))

    return "\n".join(lines).rstrip() + "\n"


def _format_sdk_section(host: HostCoverage, guest32: Guest32Coverage, sdk_catalog: SdkCatalog) -> list[str]:
    """Formats the per-framework and per-core-class iOS 6.1 SDK coverage tables."""
    lines: list[str] = ["## iOS 6.1 SDK Framework Coverage", ""]
    lines.append("| Framework | 64-bit Funcs | 32-bit Funcs | 64-bit Data | 32-bit Data | ObjC Classes | Selectors |")
    lines.append("|---|---:|---:|---:|---:|---:|---:|")

    total_funcs = total_funcs_64 = total_funcs_32 = 0
    total_data = total_data_64 = total_data_32 = 0
    total_classes = total_classes_hit = 0

    for framework_name in sorted(sdk_catalog.frameworks):
        summary = sdk_catalog.frameworks[framework_name]
        func_64 = len(summary.functions & host.functions)
        func_32 = len(summary.functions & guest32.functions)
        data_64 = len(summary.data_symbols & host.data_symbols)
        data_32 = len(summary.data_symbols & guest32.data_symbols)
        class_hit = len(summary.classes & set(host.classes))
        selector_hit = len(summary.selectors & host.all_selectors)

        total_funcs += len(summary.functions)
        total_funcs_64 += func_64
        total_funcs_32 += func_32
        total_data += len(summary.data_symbols)
        total_data_64 += data_64
        total_data_32 += data_32
        total_classes += len(summary.classes)
        total_classes_hit += class_hit

        lines.append(
            f"| {framework_name} | {_ratio(func_64, len(summary.functions))} | "
            f"{_ratio(func_32, len(summary.functions))} | {_ratio(data_64, len(summary.data_symbols))} | "
            f"{_ratio(data_32, len(summary.data_symbols))} | {_ratio(class_hit, len(summary.classes))} | "
            f"{_ratio(selector_hit, len(summary.selectors))} |"
        )

    lines.append(
        f"| **Total** | **{_ratio(total_funcs_64, total_funcs)}** | "
        f"**{_ratio(total_funcs_32, total_funcs)}** | **{_ratio(total_data_64, total_data)}** | "
        f"**{_ratio(total_data_32, total_data)}** | **{_ratio(total_classes_hit, total_classes)}** | — |"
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
        missing_sample = sorted(sdk_selectors - implemented)[:SAMPLE_MISSING_LIMIT]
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
        examples = ", ".join(sorted(set(symbol_to_games[symbol_name]))[:EXAMPLE_GAMES_LIMIT])
        lines.append(f"| `{symbol_name}` | {count} | {examples} |")
    lines.append("")
    return lines


def _ratio(hit: int, total: int) -> str:
    """Formats `hit/total (pct%)` safely when `total == 0`."""
    if total == 0:
        return "0/0 (—)"
    percent = (hit * 100.0) / total
    return f"{hit}/{total} ({percent:.1f}%)"
