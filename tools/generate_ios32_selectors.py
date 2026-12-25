#!/usr/bin/env python3
"""Generates `ios/src/iphone_32bit/objects/framework_selectors.tsv` from Apple's iOS 6.1 SDK headers.

Run by developers after changing type-encoding rules or upgrading the header index. Uses
`tools/ios32_headers.py` (Clang JSON AST over all 49 iOS 6.1 frameworks) to emit armv7
Objective-C encodings, calling-convention notes, and subclass-ordered `class:` overrides.

Main parts, in order: curated note tables and default class preferences, AST method extraction,
conflict resolution and row ordering, and TSV formatting with built-in sanity checks.

Usage: `python3 tools/generate_ios32_selectors.py [sdk_path] [output.tsv] [newer_simulator_sdk]`
Use a fresh output path to regenerate existing encodings from scratch. An existing
output keeps its reviewed rows and receives newly generated selectors.
"""

from __future__ import annotations

import sys
from collections import Counter
from dataclasses import dataclass
from pathlib import Path

import ios32_headers

DEFAULT_OUTPUT_PATH = Path(__file__).resolve().parent.parent / "ios/src/iphone_32bit/objects/framework_selectors.tsv"

# Selectors with counted `id *` or `CGFloat *` arrays read before the host call.
IN_ARRAY_SELECTORS = {
    "addObjects:count:",
    "arrayWithObjects:count:",
    "dictionaryWithObjects:forKeys:count:",
    "initWithObjects:count:",
    "initWithObjects:forKeys:count:",
    "initWithValues:count:",
    "orderedSetWithObjects:count:",
    "replaceObjectsInRange:withObjects:count:",
    "setLineDash:count:phase:",
    "setWithObjects:count:",
    "vectorWithValues:count:",
}

# Selectors with counted `id *` arrays written by the host call.
OUT_ARRAY_SELECTORS = {
    "countByEnumeratingWithState:objects:count:",
    "getObjects:range:",
}

# Selectors with arrays filled by the host up to the integer written to an out-parameter.
COUNTED_OUT_SELECTORS = {
    "getLineDash:count:phase:",
}

# Selectors returning a host byte pointer sized by an integer out-parameter.
HOST_BYTES_SELECTORS = {
    "decodeBytesForKey:returnedLength:",
    "decodeBytesWithReturnedLength:",
}

# Selectors returning an NSInteger/NSUInteger index that may equal NSNotFound.
NOT_FOUND_SELECTORS = {
    "firstIndex",
    "indexGreaterThanIndex:",
    "indexGreaterThanOrEqualToIndex:",
    "indexInRange:options:passingTest:",
    "indexLessThanIndex:",
    "indexLessThanOrEqualToIndex:",
    "indexOfAccessibilityElement:",
    "indexOfNowPlayingItem",
    "indexOfObject:",
    "indexOfObject:inRange:",
    "indexOfObject:inSortedRange:options:usingComparator:",
    "indexOfObjectAtIndexes:options:passingTest:",
    "indexOfObjectIdenticalTo:",
    "indexOfObjectIdenticalTo:inRange:",
    "indexOfObjectPassingTest:",
    "indexOfObjectWithOptions:passingTest:",
    "indexOfResult:",
    "indexPassingTest:",
    "indexWithOptions:passingTest:",
    "lastIndex",
    "selectedIndex",
}

# Preferred general-row class when unrelated Apple classes disagree on a selector's types.
PREFERRED_DEFAULT_CLASS = {
    "acceleration": "CMAccelerometerData",
    "backgroundColor": "UIView",
    "center": "UIView",
    "currentTime": "AVAudioPlayer",
    "duration": "AVAudioPlayer",
    "fillColor": "CAShapeLayer",
    "load": "NSObject",
    "maximumValue": "UISlider",
    "minimumValue": "UISlider",
    "play": "AVAudioPlayer",
    "set": "NSSet",
    "setAnimationRepeatCount:": "UIView",
    "setBackgroundColor:": "UIView",
    "setDuration:": "CAAnimation",
    "setShadowColor:": "UILabel",
    "setTransform:": "UIView",
    "setValue:": "UISlider",
    "setVolume:": "AVAudioPlayer",
    "shadowColor": "UILabel",
    "size": "UIImage",
    "speed": "CALayer",
    "transform": "UIView",
    "type": "CAAnimation",
    "volume": "AVAudioPlayer",
    "x": "UIAcceleration",
    "y": "UIAcceleration",
    "z": "UIAcceleration",
}

# Private or third-party-bridged selectors kept from earlier 32-bit game captures.
EXTRA_SELECTOR_ROWS: list[tuple[str, str, tuple[str, ...]]] = [
    # Swift's open library asks objects what they are (shared/object/kind_questions.rs).
    ("isNSArray__", "c@:", ()),
    ("isNSCFConstantString__", "c@:", ()),
    ("isNSData__", "c@:", ()),
    ("isNSDate__", "c@:", ()),
    ("isNSDictionary__", "c@:", ()),
    ("isNSNumber__", "c@:", ()),
    ("isNSObject__", "c@:", ()),
    ("isNSOrderedSet__", "c@:", ()),
    ("isNSSet__", "c@:", ()),
    ("isNSString__", "c@:", ()),
    ("isNSTimeZone__", "c@:", ()),
    ("isNSValue__", "c@:", ()),
    ("_unhighlight", "v@:", ()),
    ("ccTouchCancelled:withEvent:", "v@:@@", ()),
    ("ccTouchEnded:withEvent:", "v@:@@", ()),
    ("ccTouchMoved:withEvent:", "v@:@@", ()),
    ("ccTouchesCancelled:withEvent:", "v@:@@", ()),
    ("ccTouchesMoved:withEvent:", "v@:@@", ()),
    ("cdAudioSourceFileDidChange:", "v@:@", ()),
    ("dialog:didFailWithError:", "v@:@@", ()),
    ("dialog:shouldOpenURLInExternalBrowser:", "c@:@@", ()),
    ("dialogCompleteWithUrl:", "v@:@", ()),
    ("dialogDidNotComplete:", "v@:@", ()),
    ("dialogDidNotCompleteWithUrl:", "v@:@", ()),
    ("hudWasHidden:", "v@:@", ()),
    ("performBlock:waitUntilDone:", "v@:@?c", ()),
    ("performBlock:withObject:waitUntilDone:", "v@:@?@c", ()),
    ("pointMostlyInside:withEvent:", "c@:{CGPoint=ff}@", ()),
    ("proxyForJson", "@@:", ()),
    ("setTracking:", "v@:c", ()),
    ("updateProjection", "v@:", ()),
]

# Public additions supported by the host but missing from the iOS 6.1 SDK.
# CGFloat is float on armv7 and widens on the host, unlike C float.
NEWER_FRAMEWORK_ROWS: list[tuple[str, str, tuple[str, ...]]] = [
    # UIKit screen, controller, animation and notification APIs.
    ("animateKeyframesWithDuration:delay:options:animations:completion:", "v@:ddI@?@?", ()),
    (
        "animateWithDuration:delay:usingSpringWithDamping:initialSpringVelocity:options:animations:completion:",
        "v@:ddffI@?@?",
        (),
    ),
    ("application:didRegisterUserNotificationSettings:", "v@:@@", ()),
    ("categories", "@@:", ()),
    ("currentUserNotificationSettings", "@@:", ()),
    ("edgesForExtendedLayout", "I@:", ()),
    ("nativeBounds", "{CGRect={CGPoint=ff}{CGSize=ff}}@:", ()),
    ("nativeScale", "f@:", ()),
    ("performWithoutAnimation:", "v@:@?", ()),
    ("preferredStatusBarStyle", "i@:", ()),
    ("prefersStatusBarHidden", "c@:", ()),
    ("preferredContentSize", "{CGSize=ff}@:", ()),
    ("registerForRemoteNotifications", "v@:", ()),
    ("registerUserNotificationSettings:", "v@:@", ()),
    ("setAutomaticallyAdjustsScrollViewInsets:", "v@:c", ()),
    ("setEdgesForExtendedLayout:", "v@:I", ()),
    ("setExtendedLayoutIncludesOpaqueBars:", "v@:c", ()),
    ("setNeedsStatusBarAppearanceUpdate", "v@:", ()),
    ("setPreferredContentSize:", "v@:{CGSize=ff}", ()),
    ("settingsForTypes:categories:", "@@:I@", ()),
    ("types", "I@:", ()),
    # Foundation data and URL session APIs.
    ("base64EncodedDataWithOptions:", "@@:I", ()),
    ("base64EncodedStringWithOptions:", "@@:I", ()),
    ("initWithBase64EncodedData:options:", "@@:@I", ()),
    ("initWithBase64EncodedString:options:", "@@:@I", ()),
    ("stringByAddingPercentEncodingWithAllowedCharacters:", "@@:@", ()),
    ("stringByRemovingPercentEncoding", "@@:", ()),
    ("backgroundSessionConfigurationWithIdentifier:", "@@:@", ()),
    ("countOfBytesExpectedToReceive", "q@:", ()),
    ("countOfBytesReceived", "q@:", ()),
    ("dataTaskWithRequest:", "@@:@", ()),
    ("dataTaskWithRequest:completionHandler:", "@@:@@?", ()),
    ("dataTaskWithURL:", "@@:@", ()),
    ("dataTaskWithURL:completionHandler:", "@@:@@?", ()),
    ("defaultSessionConfiguration", "@@:", ()),
    ("downloadTaskWithRequest:", "@@:@", ()),
    ("downloadTaskWithRequest:completionHandler:", "@@:@@?", ()),
    ("downloadTaskWithURL:", "@@:@", ()),
    ("downloadTaskWithURL:completionHandler:", "@@:@@?", ()),
    ("ephemeralSessionConfiguration", "@@:", ()),
    ("finishTasksAndInvalidate", "v@:", ()),
    ("invalidateAndCancel", "v@:", ()),
    ("requestCachePolicy", "I@:", ()),
    ("sessionWithConfiguration:", "@@:@", ()),
    ("sessionWithConfiguration:delegate:delegateQueue:", "@@:@@@", ()),
    ("setHTTPAdditionalHeaders:", "v@:@", ()),
    ("setRequestCachePolicy:", "v@:I", ()),
    ("setTimeoutIntervalForRequest:", "v@:d", ()),
    ("setTimeoutIntervalForResource:", "v@:d", ()),
    ("sharedSession", "@@:", ()),
    ("taskIdentifier", "I@:", ()),
    ("timeoutIntervalForRequest", "d@:", ()),
    ("timeoutIntervalForResource", "d@:", ()),
    # QuartzCore display-link timing.
    ("targetTimestamp", "d@:", ()),
    # iAd install attribution (iOS 7.1 to 9).
    ("addClientToSegments:replaceExisting:", "v@:@c", ()),
    ("determineAppInstallationAttributionWithCompletionHandler:", "v@:@?", ()),
    ("lookupAdConversionDetails:", "v@:@?", ()),
    ("requestAttributionDetailsWithBlock:", "v@:@?", ()),
    ("sharedClient", "@@:", ()),
    # HTML text, link opening and Dynamic Type (iOS 7 to 10).
    ("initWithData:options:documentAttributes:error:", "@@:@@^@^@", ()),
    ("openURL:options:completionHandler:", "v@:@@@?", ()),
    ("preferredContentSizeCategory", "@@:", ()),
    ("preferredFontForTextStyle:", "@@:@", ()),
    ("systemFontOfSize:weight:", "@@:ff", ()),
    # Game controllers (iOS 7).
    ("buttonA", "@@:", ()),
    ("buttonB", "@@:", ()),
    ("buttonX", "@@:", ()),
    ("buttonY", "@@:", ()),
    ("controller", "@@:", ()),
    ("controllerPausedHandler", "@?@:", ()),
    ("controllers", "@@:", ()),
    ("down", "@@:", ()),
    ("dpad", "@@:", ()),
    ("extendedGamepad", "@@:", ()),
    ("gamepad", "@@:", ()),
    ("handlerQueue", "@@:", ()),
    ("isAnalog", "c@:", ()),
    ("isAttachedToDevice", "c@:", ()),
    ("isPressed", "c@:", ()),
    ("left", "@@:", ()),
    ("leftShoulder", "@@:", ()),
    ("leftThumbstick", "@@:", ()),
    ("leftTrigger", "@@:", ()),
    ("playerIndex", "i@:", ()),
    ("pressedChangedHandler", "@?@:", ()),
    ("right", "@@:", ()),
    ("rightShoulder", "@@:", ()),
    ("rightThumbstick", "@@:", ()),
    ("rightTrigger", "@@:", ()),
    ("saveSnapshot", "@@:", ()),
    ("setControllerPausedHandler:", "v@:@?", ()),
    ("setHandlerQueue:", "v@:@", ()),
    ("setPlayerIndex:", "v@:i", ()),
    ("setPressedChangedHandler:", "v@:@?", ()),
    ("setValueChangedHandler:", "v@:@?", ()),
    ("startWirelessControllerDiscoveryWithCompletionHandler:", "v@:@?", ()),
    ("stopWirelessControllerDiscovery", "v@:", ()),
    ("up", "@@:", ()),
    ("value", "f@:", ("float-result", "class:GCControllerAxisInput")),
    ("value", "f@:", ("float-result", "class:GCControllerButtonInput")),
    ("valueChangedHandler", "@?@:", ()),
    ("vendorName", "@@:", ()),
    ("xAxis", "@@:", ()),
    ("yAxis", "@@:", ()),
]

CORE_CLASS_PREFIXES = ("NS", "UI", "CA", "AV", "CG", "CL", "MP", "GK", "SK")

HEADER_COMMENT = """\
# Objective-C type encodings (armv7) for Apple iOS 6.1 framework selectors sent
# by 32-bit games. Generated by tools/generate_ios32_selectors.py from Apple's
# local iOS 6.1 SDK headers (~/.cache/apple-ref/ios61-sim).
#
# Rows for newer kits (SpriteKit, SceneKit, GameplayKit and more) were made from
# the shapes of our own functions, with CGFloat and double told apart by hand.
#
# Columns: selector, armv7 encoding (return, self, _cmd, arguments), and optional
# comma-separated notes:
#   format       last fixed argument is a printf-style format followed by varargs;
#   nil-list     variadic object arguments follow, ended by nil;
#   va-list      last argument is a va_list for the preceding format string;
#   float        scalar 'f' arguments are C float on 64-bit too (not CGFloat);
#   float-result a scalar 'f' result is C float on 64-bit too (not CGFloat);
#   in-array     counted id* or CGFloat* input array read before the call;
#   out-array    counted id* or CGFloat* output array filled by the host;
#   counted-out  array filled up to the integer written to an out-parameter;
#   host-bytes   returned pointer points to host bytes sized by an out-parameter;
#   not-found    integer result is an index that may be NSNotFound;
#   unsupported  this class passes four numbers in one register here: left out;
#   class:Name   override for receivers of class Name and its subclasses (ordered
#                deepest subclass first before the general row).
"""


@dataclass(frozen=True)
class MethodEntry:
    """One extracted Objective-C method declaration with its armv7 encoding and notes."""

    owner: str
    is_protocol: bool
    is_instance: bool
    encoding: str
    notes: tuple[str, ...]


def extract_methods(index: ios32_headers.SdkIndex) -> dict[str, list[MethodEntry]]:
    """Extracts every Objective-C method across interfaces, categories, and conforming protocols."""
    per_selector: dict[str, list[MethodEntry]] = {}
    protocol_methods: dict[str, list[tuple[str, MethodEntry]]] = {}
    protocol_parents: dict[str, set[str]] = {}
    class_protocols: dict[str, set[str]] = {}

    for node in index.root.get("inner", []):
        kind = node.get("kind")
        if kind == "ObjCInterfaceDecl":
            owner = node.get("name") or ""
            is_protocol = False
            if owner:
                for protocol in node.get("protocols", []):
                    protocol_name = protocol.get("name")
                    if protocol_name:
                        class_protocols.setdefault(owner, set()).add(protocol_name)
        elif kind == "ObjCCategoryDecl":
            owner = node.get("interface", {}).get("name") or node.get("classInterface", {}).get("name") or ""
            is_protocol = False
            if owner:
                for protocol in node.get("protocols", []):
                    protocol_name = protocol.get("name")
                    if protocol_name:
                        class_protocols.setdefault(owner, set()).add(protocol_name)
        elif kind == "ObjCProtocolDecl":
            owner = node.get("name") or ""
            is_protocol = True
            if owner:
                for protocol in node.get("protocols", []):
                    protocol_name = protocol.get("name")
                    if protocol_name:
                        protocol_parents.setdefault(owner, set()).add(protocol_name)
        else:
            continue

        for child in node.get("inner", []):
            if child.get("kind") != "ObjCMethodDecl":
                continue
            selector = child["name"]
            entry = _build_method_entry(index, owner, is_protocol, child)
            per_selector.setdefault(selector, []).append(entry)
            if is_protocol and owner:
                protocol_methods.setdefault(owner, []).append((selector, entry))

    # Propagate protocol methods onto concrete classes that adopt them (recursively across protocols).
    explicit_class_selectors = {
        (entry.owner, entry.is_instance, selector)
        for selector, entries in per_selector.items()
        for entry in entries
        if not entry.is_protocol and entry.owner
    }
    for class_name, direct_protocols in class_protocols.items():
        adopted = _collect_protocols(direct_protocols, protocol_parents)
        for protocol_name in sorted(adopted):
            for selector, protocol_entry in protocol_methods.get(protocol_name, []):
                if (class_name, protocol_entry.is_instance, selector) not in explicit_class_selectors:
                    per_selector.setdefault(selector, []).append(
                        MethodEntry(
                            owner=class_name,
                            is_protocol=False,
                            is_instance=protocol_entry.is_instance,
                            encoding=protocol_entry.encoding,
                            notes=protocol_entry.notes,
                        )
                    )
    return per_selector


def _collect_protocols(roots: set[str], parents: dict[str, set[str]]) -> set[str]:
    """Returns all protocols transitively inherited from `roots`."""
    found: set[str] = set()
    pending = list(roots)
    while pending:
        name = pending.pop()
        if name in found:
            continue
        found.add(name)
        pending.extend(parents.get(name, ()))
    return found


def _build_method_entry(
    index: ios32_headers.SdkIndex,
    owner: str,
    is_protocol: bool,
    method_node: dict,
) -> MethodEntry:
    """Encodes one `ObjCMethodDecl` node and derives its calling-convention notes."""
    selector = method_node["name"]
    return_code = index.encode_objc_type(method_node.get("returnType", {}))
    parameters = [child for child in method_node.get("inner", []) if child.get("kind") == "ParmVarDecl"]
    parameter_codes = [index.encode_objc_type(parameter.get("type", {})) for parameter in parameters]
    encoding = f"{return_code}@:{''.join(parameter_codes)}"

    notes: list[str] = []
    attributes = {child.get("kind") for child in method_node.get("inner", [])}
    is_variadic = bool(method_node.get("variadic"))
    has_va_list = any(index.is_va_list_type(parameter.get("type", {})) for parameter in parameters)

    if has_va_list and ("FormatAttr" in attributes or "format" in selector.lower()):
        notes.append("va-list")
    elif is_variadic and ("FormatAttr" in attributes or selector.endswith("Format:")):
        notes.append("format")
    elif "SentinelAttr" in attributes and is_variadic:
        notes.append("nil-list")

    if any(index.is_real_float(parameter.get("type", {})) for parameter in parameters):
        notes.append("float")
    if index.is_real_float(method_node.get("returnType", {})):
        notes.append("float-result")
    if selector in IN_ARRAY_SELECTORS:
        notes.append("in-array")
    if selector in OUT_ARRAY_SELECTORS:
        notes.append("out-array")
    if selector in COUNTED_OUT_SELECTORS:
        notes.append("counted-out")
    if selector in HOST_BYTES_SELECTORS:
        notes.append("host-bytes")
    if selector in NOT_FOUND_SELECTORS:
        notes.append("not-found")

    return MethodEntry(
        owner=owner,
        is_protocol=is_protocol,
        is_instance=bool(method_node.get("instance", True)),
        encoding=encoding,
        notes=tuple(sorted(set(notes))),
    )


def resolve_selector_rows(
    index: ios32_headers.SdkIndex,
    per_selector: dict[str, list[MethodEntry]],
) -> list[tuple[str, str, tuple[str, ...]]]:
    """Resolves per-class conflicts and emits general plus `class:` rows for all selectors."""
    rows: list[tuple[str, str, tuple[str, ...]]] = []

    for selector in sorted(per_selector):
        entries = per_selector[selector]
        class_signatures = _collapse_class_entries(entries)
        default_signature = _pick_default_signature(selector, entries, class_signatures)
        rows.append((selector, default_signature[0], default_signature[1]))

        # Emit `class:Name` overrides whenever a class differs from its inherited row (ancestor or default).
        overrides: list[tuple[str, str, tuple[str, ...]]] = []
        for class_name, signature in class_signatures.items():
            if _inherited_signature(index, class_name, class_signatures, default_signature) == signature:
                continue
            overrides.append((class_name, signature[0], signature[1]))

        # Order deepest subclasses before superclasses so `get_for` matches the most specific class first.
        overrides.sort(key=lambda item: (-index.class_depth(item[0]), item[0]))
        for class_name, encoding, notes in overrides:
            combined_notes = tuple(list(notes) + [f"class:{class_name}"])
            rows.append((selector, encoding, combined_notes))

    known_selectors = set(per_selector)
    for selector, encoding, notes in EXTRA_SELECTOR_ROWS + NEWER_FRAMEWORK_ROWS:
        is_override = any(note.startswith("class:") for note in notes)
        if selector not in known_selectors or is_override:
            rows.append((selector, encoding, notes))

    return rows


def _collapse_class_entries(entries: list[MethodEntry]) -> dict[str, tuple[str, tuple[str, ...]]]:
    """Maps each concrete class name to one resolved `(encoding, notes)` pair."""
    grouped: dict[str, list[tuple[str, tuple[str, ...]]]] = {}
    for entry in entries:
        if entry.is_protocol or not entry.owner:
            continue
        grouped.setdefault(entry.owner, []).append((entry.encoding, entry.notes))

    resolved: dict[str, tuple[str, tuple[str, ...]]] = {}
    for class_name, candidates in grouped.items():
        unique = sorted(set(candidates))
        if len(unique) == 1:
            resolved[class_name] = unique[0]
        else:
            # Prefer a non-void return when a class defines both `+sel` and `-sel` (e.g. NSThread).
            non_void = [candidate for candidate in unique if not candidate[0].startswith("v@:")]
            resolved[class_name] = non_void[0] if non_void else unique[0]
    return resolved


def _pick_default_signature(
    selector: str,
    entries: list[MethodEntry],
    class_signatures: dict[str, tuple[str, tuple[str, ...]]],
) -> tuple[str, tuple[str, ...]]:
    """Chooses the general (non-class-scoped) signature for `selector`."""
    preferred_class = PREFERRED_DEFAULT_CLASS.get(selector)
    if preferred_class and preferred_class in class_signatures:
        return class_signatures[preferred_class]

    counts = Counter(class_signatures.values())
    if not counts:
        counts = Counter((entry.encoding, entry.notes) for entry in entries)

    def rank(signature: tuple[str, tuple[str, ...]]) -> tuple[int, int, str]:
        core_hits = sum(
            1
            for class_name, candidate in class_signatures.items()
            if candidate == signature and class_name.startswith(CORE_CLASS_PREFIXES)
        )
        return (counts[signature], core_hits, signature[0])

    return max(counts, key=rank)


def _inherited_signature(
    index: ios32_headers.SdkIndex,
    class_name: str,
    class_signatures: dict[str, tuple[str, tuple[str, ...]]],
    default_signature: tuple[str, tuple[str, ...]],
) -> tuple[str, tuple[str, ...]]:
    """Returns the effective signature inherited from `class_name`'s nearest superclass."""
    current = index.objc_classes.get(class_name)
    visited: set[str] = set()
    while current and current not in visited:
        visited.add(current)
        if current in class_signatures:
            return class_signatures[current]
        current = index.objc_classes.get(current)
    return default_signature


def format_tsv(rows: list[tuple[str, str, tuple[str, ...]]]) -> str:
    """Formats validated selector rows into the `framework_selectors.tsv` text format."""
    seen_general: set[str] = set()
    seen_scoped: set[tuple[str, str]] = set()
    lines = [HEADER_COMMENT.rstrip("\n")]

    for selector, encoding, notes in rows:
        class_note = next((note[6:] for note in notes if note.startswith("class:")), None)
        if class_note is not None:
            key = (selector, class_note)
            if key in seen_scoped:
                raise ValueError(f"duplicate class row for {selector} ({class_note})")
            seen_scoped.add(key)
        else:
            if selector in seen_general:
                raise ValueError(f"duplicate general row for {selector}")
            seen_general.add(selector)

        if notes:
            lines.append(f"{selector}\t{encoding}\t{','.join(notes)}")
        else:
            lines.append(f"{selector}\t{encoding}")
    return "\n".join(lines) + "\n"


def main() -> None:
    """Generates `framework_selectors.tsv` from the local iOS 6.1 SDK headers."""
    sdk_path = Path(sys.argv[1]) if len(sys.argv) > 1 else ios32_headers.DEFAULT_SDK_PATH
    output_path = Path(sys.argv[2]) if len(sys.argv) > 2 else DEFAULT_OUTPUT_PATH

    index = ios32_headers.load_sdk_index(sdk_path)
    per_selector = extract_methods(index)
    rows = resolve_selector_rows(index, per_selector)
    if len(sys.argv) > 3:
        newer_index = ios32_headers.load_sdk_index(Path(sys.argv[3]))
        newer_methods = extract_methods(newer_index)
        newer_rows = resolve_selector_rows(newer_index, newer_methods)
        known_selectors = {selector for selector, _, _ in rows}
        rows.extend(row for row in newer_rows if row[0] not in known_selectors)

    if output_path.is_file():
        existing_table = output_path.read_text()
        known_selectors = {
            line.split("\t", 1)[0] for line in existing_table.splitlines() if line and not line.startswith("#")
        }
        added_rows = [row for row in rows if row[0] not in known_selectors]
        formatted_rows = format_tsv(added_rows).removeprefix(HEADER_COMMENT)
        output_path.write_text(existing_table.rstrip("\n") + "\n" + formatted_rows)
        rows = added_rows
    else:
        output_path.write_text(format_tsv(rows))

    general_count = sum(1 for _, _, notes in rows if not any(note.startswith("class:") for note in notes))
    override_count = len(rows) - general_count
    print(
        f"added to {output_path}: {general_count} selectors, {override_count} class overrides ({len(rows)} rows)",
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
