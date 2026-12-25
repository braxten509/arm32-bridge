#!/usr/bin/env python3
"""Generates `ios/src/iphone_32bit/objects/bridge/block_signatures.tsv` from iOS 6.1 headers.

Run by developers after changing type-encoding rules or updating the iOS 6.1 SDK index.
Uses `tools/ios32_headers.py` (Clang JSON AST across all 49 iOS 6.1 frameworks) to emit
armv7 Objective-C block type encodings for every framework method taking a block parameter,
so GCC 4.2 / LLVM-GCC 4.2 signatureless blocks marshal arguments safely on 32-bit games.

Main parts, in order: path constants, preferred default classes and post-iOS-6.1 overrides,
block-parameter AST extraction, conflict resolution, TSV formatting with sanity checks, and
CLI entry point.

Usage: `python3 tools/generate_ios32_block_signatures.py [sdk_path] [output.tsv]`
"""

from __future__ import annotations

import re
import sys
from collections import Counter
from pathlib import Path

import ios32_headers

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUTPUT_PATH = REPO_ROOT / "ios/src/iphone_32bit/objects/bridge/block_signatures.tsv"

# Preferred default class when unrelated classes disagree on a block parameter's signature.
PREFERRED_DEFAULT_CLASS = {
    ("enumerateObjectsUsingBlock:", 2): "NSArray",
    ("enumerateObjectsWithOptions:usingBlock:", 3): "NSArray",
    ("setCompletionHandler:", 2): "SLComposeViewController",
}

# Post-iOS-6.1 (iOS 7-10) framework block methods preserved alongside iOS 6.1 SDK methods.
POST_IOS61_BLOCK_ROWS: tuple[tuple[str, int, str], ...] = (
    ("animateKeyframesWithDuration:delay:options:animations:completion:", 5, "v@?"),
    ("animateKeyframesWithDuration:delay:options:animations:completion:", 6, "v@?c"),
    (
        "animateWithDuration:delay:usingSpringWithDamping:initialSpringVelocity:options:animations:completion:",
        7,
        "v@?",
    ),
    (
        "animateWithDuration:delay:usingSpringWithDamping:initialSpringVelocity:options:animations:completion:",
        8,
        "v@?c",
    ),
    ("dataTaskWithRequest:completionHandler:", 3, "v@?@@@"),
    ("dataTaskWithURL:completionHandler:", 3, "v@?@@@"),
    ("downloadTaskWithRequest:completionHandler:", 3, "v@?@@@"),
    ("downloadTaskWithURL:completionHandler:", 3, "v@?@@@"),
    ("endTurnWithNextParticipants:turnTimeout:matchData:completionHandler:", 5, "v@?@"),
    ("loadDefaultLeaderboardIdentifierWithCompletionHandler:", 2, "v@?@@"),
    ("loadFriendPlayersWithCompletionHandler:", 2, "v@?@@"),
    ("loadReceivedChallengesWithCompletionHandler:", 2, "v@?@@"),
    ("openURL:options:completionHandler:", 4, "v@?c"),
    ("participantQuitInTurnWithOutcome:nextParticipant:matchData:completionHandler:", 5, "v@?@"),
    ("requestAccessForMediaType:completionHandler:", 3, "v@?c"),
    ("segueWithIdentifier:source:destination:performHandler:", 5, "v@?"),
    ("setRecipientResponseHandler:", 2, "v@?@i"),
    ("showBannerWithTitle:message:duration:completionHandler:", 5, "v@?"),
    ("setControllerPausedHandler:", 2, "v@?@"),
    ("setPressedChangedHandler:", 2, "v@?@fc\tfloat"),
    ("GCControllerAxisInput:setValueChangedHandler:", 2, "v@?@f\tfloat"),
    ("GCControllerButtonInput:setValueChangedHandler:", 2, "v@?@fc\tfloat"),
    ("GCControllerDirectionPad:setValueChangedHandler:", 2, "v@?@ff\tfloat"),
    ("GCExtendedGamepad:setValueChangedHandler:", 2, "v@?@@"),
    ("GCGamepad:setValueChangedHandler:", 2, "v@?@@"),
    ("startWirelessControllerDiscoveryWithCompletionHandler:", 2, "v@?"),
)

HEADER_COMMENT = """\
# Objective-C armv7 fallback block type encodings for Apple iOS 6.1 framework
# methods (plus common iOS 7-10 methods) that accept block parameters. Generated
# by tools/generate_ios32_block_signatures.py from ~/.cache/apple-ref/ios61-sim.
#
# Columns: selector (or ClassName:selector for class-specific overrides),
# argument_index (0=self, 1=_cmd, 2=first parameter), armv7 block encoding, and
# "float" where its 'f' arguments are C float on 64-bit too (not CGFloat).
"""


def extract_block_parameters(index: ios32_headers.SdkIndex) -> dict[tuple[str, int], dict[str, str]]:
    """Extracts `{(selector, arg_index): {owner_name: block_encoding}}` from the SDK AST."""
    by_slot: dict[tuple[str, int], dict[str, str]] = {}

    for node in index.root.get("inner", []):
        kind = node.get("kind")
        if kind == "ObjCInterfaceDecl":
            owner = node.get("name") or ""
        elif kind == "ObjCCategoryDecl":
            owner = node.get("interface", {}).get("name") or node.get("classInterface", {}).get("name") or ""
        elif kind == "ObjCProtocolDecl":
            owner = node.get("name") or ""
        else:
            continue

        for child in node.get("inner", []):
            if child.get("kind") != "ObjCMethodDecl":
                continue
            selector = child.get("name", "")
            parameters = [item for item in child.get("inner", []) if item.get("kind") == "ParmVarDecl"]
            for offset, parameter in enumerate(parameters):
                type_info = parameter.get("type", {})
                qualified = type_info.get("qualType", "")
                desugared = type_info.get("desugaredQualType", qualified)
                if "(^" not in qualified and "(^" not in desugared:
                    continue
                encoding = _encode_block_type(index, qualified, desugared)
                if encoding is None:
                    raise ValueError(f"cannot encode block parameter on {owner}.{selector}#{offset + 2}: {desugared!r}")
                by_slot.setdefault((selector, offset + 2), {})[owner] = encoding

    return by_slot


def resolve_rows(
    index: ios32_headers.SdkIndex,
    by_slot: dict[tuple[str, int], dict[str, str]],
) -> list[tuple[str, int, str]]:
    """Resolves per-class block conflicts and appends curated post-iOS-6.1 methods."""
    rows: list[tuple[str, int, str]] = []
    seen_general: set[tuple[str, int]] = set()

    for key in sorted(by_slot):
        selector, argument_index = key
        owners = by_slot[key]
        default_encoding = _pick_default_encoding(key, owners)
        rows.append((selector, argument_index, default_encoding))
        seen_general.add(key)

        has_conflict = len(set(owners.values())) > 1
        overrides: dict[str, str] = {
            owner: encoding
            for owner, encoding in sorted(owners.items())
            if owner and owner in index.objc_classes and (has_conflict or encoding != default_encoding)
        }
        # Propagate overrides to known SDK subclasses so lookup works even before runtime defines them.
        for class_name in sorted(index.objc_classes):
            if class_name in overrides or class_name in owners:
                continue
            ancestor = index.objc_classes.get(class_name)
            visited: set[str] = set()
            while ancestor and ancestor not in visited:
                visited.add(ancestor)
                if ancestor in overrides:
                    if overrides[ancestor] != default_encoding:
                        overrides[class_name] = overrides[ancestor]
                    break
                if ancestor in owners:
                    break
                ancestor = index.objc_classes.get(ancestor)
        ordered_overrides = sorted(overrides.items(), key=lambda item: (-index.class_depth(item[0]), item[0]))
        for owner, encoding in ordered_overrides:
            rows.append((f"{owner}:{selector}", argument_index, encoding))

    for selector, argument_index, encoding in sorted(POST_IOS61_BLOCK_ROWS):
        if (selector, argument_index) not in seen_general:
            rows.append((selector, argument_index, encoding))

    return rows


def format_tsv(rows: list[tuple[str, int, str]]) -> str:
    """Validates key fallback rows and formats `block_signatures.tsv`."""
    lookup = {(key, argument_index): encoding for key, argument_index, encoding in rows}
    required_checks = {
        ("enumerateObjectsUsingBlock:", 2): "v@?@I^c",
        ("NSSet:enumerateObjectsUsingBlock:", 2): "v@?@^c",
        ("enumerateKeysAndObjectsUsingBlock:", 2): "v@?@@^c",
        ("sortedArrayUsingComparator:", 2): "i@?@@",
        ("animateWithDuration:animations:completion:", 3): "v@?",
        ("animateWithDuration:animations:completion:", 4): "v@?c",
        ("seekToTime:completionHandler:", 3): "v@?c",
        ("setCompletionHandler:", 2): "v@?i",
        ("UIActivityViewController:setCompletionHandler:", 2): "v@?@c",
    }
    for check_key, expected in required_checks.items():
        actual = lookup.get(check_key)
        if actual != expected:
            raise AssertionError(
                f"block signature sanity check failed for {check_key}: got {actual!r}, want {expected!r}"
            )

    lines = [HEADER_COMMENT.rstrip("\n")]
    for key, argument_index, encoding in rows:
        lines.append(f"{key}\t{argument_index}\t{encoding}")
    return "\n".join(lines) + "\n"


def _encode_block_type(index: ios32_headers.SdkIndex, qualified: str, desugared: str) -> str | None:
    """Parses a Clang block type string and encodes `<return>@?<parameters>` for armv7."""
    source = desugared if "(^" in desugared else qualified
    marker = re.search(r"\(\^\s*[A-Za-z0-9_]*\)\s*\(", source)
    if not marker:
        return None
    return_type = source[: marker.start()].strip()
    start = marker.end()
    depth = 1
    cursor = start
    while cursor < len(source) and depth > 0:
        character = source[cursor]
        if character == "(":
            depth += 1
        elif character == ")":
            depth -= 1
        cursor += 1
    parameter_text = source[start : cursor - 1].strip()
    parameter_types = _split_parameter_list(parameter_text)
    return_code = index.encode_type_strings(return_type, return_type)
    parameter_codes = [index.encode_type_strings(item, item) for item in parameter_types]
    return f"{return_code}@?{''.join(parameter_codes)}"


def _split_parameter_list(parameter_text: str) -> list[str]:
    """Splits a C/Objective-C parameter type list at top-level commas."""
    if not parameter_text or parameter_text == "void":
        return []
    result: list[str] = []
    current: list[str] = []
    depth = 0
    for character in parameter_text + ",":
        if character in "(<[":
            depth += 1
        elif character in ")>]":
            depth -= 1
        if character == "," and depth == 0:
            piece = "".join(current).strip()
            if piece:
                result.append(piece)
            current = []
        else:
            current.append(character)
    return result


def _pick_default_encoding(key: tuple[str, int], owners: dict[str, str]) -> str:
    """Chooses the general fallback encoding for `(selector, argument_index)`."""
    preferred = PREFERRED_DEFAULT_CLASS.get(key)
    if preferred and preferred in owners:
        return owners[preferred]
    counts = Counter(owners.values())
    return max(counts, key=lambda encoding: (counts[encoding], encoding))


def main() -> None:
    """Generates `block_signatures.tsv` from the local iOS 6.1 SDK headers."""
    sdk_path = Path(sys.argv[1]) if len(sys.argv) > 1 else ios32_headers.DEFAULT_SDK_PATH
    output_path = Path(sys.argv[2]) if len(sys.argv) > 2 else DEFAULT_OUTPUT_PATH
    index = ios32_headers.load_sdk_index(sdk_path)
    by_slot = extract_block_parameters(index)
    rows = resolve_rows(index, by_slot)
    output_path.write_text(format_tsv(rows))
    print(f"Wrote {output_path} ({len(rows)} rows across {len(by_slot)} SDK method slots)")


if __name__ == "__main__":
    main()
