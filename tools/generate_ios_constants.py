#!/usr/bin/env python3
"""Generates `ios/src/apple/shared/sdk_constants.tsv` by asking a running iPhone for each public constant.

Run by developers when the table is refreshed. The names and types come from the public SDK headers
(`tools/ios32_headers.py`). The values come from a small program of ours that this tool writes: it runs
on Apple's iPhone simulator on a Mac, looks each name up and prints what it holds. Nothing is read out
of Apple's files.

Main parts, in order: path constants and later names, the program's text, target symbol collection, the
program writer, the answer reader, handwritten-constant mismatch checker, TSV formatter, and command.

Usage:
  `python3 tools/generate_ios_constants.py program > constants.m`  (build and run it on the simulator)
  `python3 tools/generate_ios_constants.py table answers.txt [output.tsv]`
"""

from __future__ import annotations

import json
import re
import sys
from collections import Counter
from pathlib import Path

import ios32_headers

REPO_ROOT = Path(__file__).resolve().parent.parent
GENERATED_WRAPPERS_PATH = REPO_ROOT / "ios/src/iphone_32bit/apple/generated.rs"
APPLE_SOURCE_ROOT = REPO_ROOT / "ios/src/apple"
DEFAULT_OUTPUT_PATH = REPO_ROOT / "ios/src/apple/shared/sdk_constants.tsv"

# Public constants newer than the headers, imported by late 32-bit games.
LATER_STRING_CONSTANTS = (
    "NSAttachmentAttributeName",
    "NSBaselineOffsetAttributeName",
    "NSExpansionAttributeName",
    "NSLinkAttributeName",
    "NSObliquenessAttributeName",
    "NSWritingDirectionAttributeName",
    "SKStoreProductParameterAffiliateToken",
    "SKStoreProductParameterCampaignToken",
    "SKStoreProductParameterProviderToken",
    "UIApplicationOpenSettingsURLString",
    "UIApplicationOpenURLOptionsAnnotationKey",
    "UIApplicationOpenURLOptionsSourceApplicationKey",
)

# Public constants today's iPhones no longer have. Games only pass them back to us, so each stands for its own name.
GONE_STRING_CONSTANTS = (
    "AVVideoCodecAppleProRes422",
    "AVVideoCodecAppleProRes4444",
    "MPMoviePlayerContentPreloadDidFinishNotification",
    "NKIssueDownloadCompletedNotification",
    "PKErrorDomain",
    "kCVImageBufferTransferFunction_EBU_3213",
    "kCVImageBufferTransferFunction_SMPTE_C",
    "kSCNetworkInterfaceTypeIrDA",
)

# Constants that say which iOS is running: Game Bridge gives its own (core_foundation/mod.rs).
OWN_VERSION_NUMBERS = ("NSCoreDataVersionNumber", "NSFoundationVersionNumber", "kCFCoreFoundationVersionNumber")

# Apple's names start this way; the rest in the headers are the C library's own variables.
CONSTANT_NAME = re.compile(r"k?[A-Z]")

# `const float` in the oldest headers, but as wide as every other screen number on a 64-bit iPhone.
WIDE_FLOATS = ("UIScrollViewDecelerationRateFast", "UIScrollViewDecelerationRateNormal")

# What a header type is on a 64-bit iPhone, in the words of the program below.
SCALAR_TYPES = {
    # Four bytes, kept as they are.
    "float": "u32",
    "CGFloat": "double",
    "double": "double",
    "CFTimeInterval": "double",
    "NSTimeInterval": "double",
    "CLLocationAccuracy": "double",
    "CLLocationDegrees": "double",
    "CLLocationDistance": "double",
    "int": "u32",
    "SInt32": "u32",
    "CIFormat": "u32",
    "UIAccessibilityNotifications": "u32",
    "UIAccessibilityTraits": "u64",
    "CFIndex": "usize",
    "CGSize": "size",
}

HEADER_COMMENT = """\
# Public string and number constants of Apple's iPhone frameworks, as a running iPhone (simulator)
# answers for each name in the public headers. Made by tools/generate_ios_constants.py.
#
# Columns: symbol, kind (string | f64 | u64 | u32 | usize | size), value.
# Strings are JSON-encoded; floating-point values are hex bit patterns or decimals.
"""

PROGRAM = r"""// Prints the value of each public constant below, one JSON line each.
// Written by tools/generate_ios_constants.py; runs on the iPhone simulator.
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#include <dlfcn.h>
#include <setjmp.h>
#include <signal.h>

static const struct { const char *name, *type; } constants[] = {
@ROWS@};

static void load_frameworks(void) {
  NSString *root = NSProcessInfo.processInfo.environment[@"SIMULATOR_ROOT"] ?: @"";
  NSString *folder = [root stringByAppendingString:@"/System/Library/Frameworks"];
  for (NSString *entry in [NSFileManager.defaultManager contentsOfDirectoryAtPath:folder error:nil]) {
    NSString *name = entry.stringByDeletingPathExtension;
    NSString *path = [NSString stringWithFormat:@"/System/Library/Frameworks/%@/%@", entry, name];
    dlopen(path.UTF8String, RTLD_LAZY | RTLD_GLOBAL);
  }
}

static sigjmp_buf next_constant;

// A name whose memory holds no object is passed over.
static void on_bad_memory(int number) { siglongjmp(next_constant, number); }

static NSString *bits(double value) {
  unsigned long long pattern;
  memcpy(&pattern, &value, sizeof pattern);
  return [NSString stringWithFormat:@"0x%016llx", pattern];
}

static void answer(const char *name, NSString *kind, NSString *value) {
  NSData *line = [NSJSONSerialization dataWithJSONObject:@[ @(name), kind, value ] options:0 error:nil];
  printf("%.*s\n", (int)line.length, (const char *)line.bytes);
}

int main(void) {
  load_frameworks();
  signal(SIGSEGV, on_bad_memory);
  signal(SIGBUS, on_bad_memory);
  signal(SIGILL, on_bad_memory);
  signal(SIGABRT, on_bad_memory);
  for (volatile size_t index = 0; index < sizeof constants / sizeof *constants; index++) {
    const char *name = constants[index].name, *type = constants[index].type;
    void *address = dlsym(RTLD_DEFAULT, name);
    if (!address) continue;
    if (sigsetjmp(next_constant, 1)) {
      printf("no object: %s\n", constants[index].name);
      continue;
    }
    if (!strcmp(type, "object")) {
      id value = *(__unsafe_unretained id *)address;
      if ([value isKindOfClass:NSString.class]) answer(name, @"string", value);
    } else if (!strcmp(type, "double")) answer(name, @"f64", bits(*(double *)address));
    else if (!strcmp(type, "u32")) answer(name, @"u32", @(*(unsigned *)address).stringValue);
    else if (!strcmp(type, "u64")) answer(name, @"u64", @(*(unsigned long long *)address).stringValue);
    else if (!strcmp(type, "usize")) answer(name, @"usize", @(*(unsigned long *)address).stringValue);
    else if (!strcmp(type, "size")) {
      CGSize size = *(CGSize *)address;
      answer(name, @"size", [NSString stringWithFormat:@"%@,%@", bits(size.width), bits(size.height)]);
    }
  }
  puts("done");
}
"""


def collect_types(sdk_path: Path) -> dict[str, str]:
    """Builds `{symbol: program type}` from the SDK's `extern` variables and the 32-bit wrappers' names."""
    types = dict.fromkeys(LATER_STRING_CONSTANTS, "object")
    # Names the wrappers know from headers Clang reads on its own.
    wrappers = GENERATED_WRAPPERS_PATH.read_text()
    match = re.search(r"fn register_constants\(\) \{(.*)\}", wrappers, re.S)
    for block in re.finditer(r"for name in \[(.*?)\]\s*\{(.*?)\}", match.group(1) if match else "", re.S):
        if "object_constant" in block.group(2):
            types.update(dict.fromkeys(re.findall(r'"([^"]+)"', block.group(1)), "object"))
    index = ios32_headers.load_sdk_index(sdk_path)
    for node in index.root.get("inner", []):
        if node.get("kind") != "VarDecl" or node.get("storageClass") != "extern" or not node.get("name"):
            continue
        declared = node["type"]["qualType"].replace("const", "").strip()
        if declared.endswith(("*", "Ref")):
            types[node["name"]] = "object"
        elif declared in SCALAR_TYPES:
            types[node["name"]] = SCALAR_TYPES[declared]
        else:
            types.pop(node["name"], None)
    types.update(dict.fromkeys(WIDE_FLOATS, "double"))
    return {name: kind for name, kind in types.items() if CONSTANT_NAME.match(name) and name not in OWN_VERSION_NUMBERS}


def write_program(types: dict[str, str]) -> str:
    """The Objective-C program that asks the simulator for every constant in `types`."""
    rows = "".join(f'  {{"{name}", "{kind}"}},\n' for name, kind in sorted(types.items()))
    return PROGRAM.replace("@ROWS@", rows)


def read_answers(path: Path) -> dict[str, tuple[str, str]]:
    """Reads the program's output into `{symbol: (kind, encoded value)}`."""
    lines = path.read_text().splitlines()
    if "done" not in lines:
        raise SystemExit(f"{path}: the program did not reach its end")
    answers: dict[str, tuple[str, str]] = {}
    for line in lines:
        if line.startswith("["):
            name, kind, value = json.loads(line)
            answers[name] = (kind, json.dumps(value, ensure_ascii=False) if kind == "string" else value)
    for name in GONE_STRING_CONSTANTS:
        answers.setdefault(name, ("string", json.dumps(name)))
    return answers


def verify_handwritten_constants(extracted: dict[str, tuple[str, str]]) -> list[str]:
    """Checks existing handwritten `NSString` constants in `ios/src/apple/` against Apple's values."""
    handwritten: dict[str, tuple[str, str]] = {}
    for source_path in sorted(APPLE_SOURCE_ROOT.rglob("*.rs")):
        if "_tests.rs" in source_path.name or source_path.name == "sdk_constants.rs":
            continue
        source = source_path.read_text()
        relative = source_path.relative_to(REPO_ROOT).as_posix()
        for match in re.finditer(r'registry\.data\(\s*"([^"]+)"\s*,\s*leak\(string::make\("([^"]*)"\)\)\s*\)', source):
            handwritten[match.group(1)] = (match.group(2), relative)
        for match in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_]*)"\s*,\s*"([^"]*)"\s*\)', source):
            name = match.group(1)
            if name in extracted and extracted[name][0] == "string":
                handwritten.setdefault(name, (match.group(2), relative))

    mismatches: list[str] = []
    for name in sorted(handwritten):
        if name not in extracted or extracted[name][0] != "string":
            continue
        apple_value = json.loads(extracted[name][1])
        ours, file_path = handwritten[name]
        if ours != apple_value:
            mismatches.append(f"{name} ({file_path}): ours={ours!r} apple={apple_value!r}")
    return mismatches


def format_tsv(extracted: dict[str, tuple[str, str]]) -> str:
    """Formats sorted `(symbol, kind, value)` rows into `sdk_constants.tsv`."""
    lines = [HEADER_COMMENT.rstrip("\n")]
    for symbol_name in sorted(extracted):
        kind, encoded_value = extracted[symbol_name]
        lines.append(f"{symbol_name}\t{kind}\t{encoded_value}")
    return "\n".join(lines) + "\n"


def main() -> None:
    """Writes the asking program, or turns its answers into `sdk_constants.tsv`."""
    if sys.argv[1:] == ["program"]:
        print(write_program(collect_types(ios32_headers.DEFAULT_SDK_PATH)), end="")
        return
    if len(sys.argv) not in (3, 4) or sys.argv[1] != "table":
        raise SystemExit(__doc__)
    output_path = Path(sys.argv[3]) if len(sys.argv) > 3 else DEFAULT_OUTPUT_PATH
    answers = read_answers(Path(sys.argv[2]))
    mismatches = verify_handwritten_constants(answers)
    if mismatches:
        raise SystemExit("Handwritten constants that differ from Apple's:\n  " + "\n  ".join(mismatches))
    output_path.write_text(format_tsv(answers))
    counts = Counter(kind for kind, _ in answers.values())
    print(f"Wrote {output_path} ({len(answers)} constants: {dict(sorted(counts.items()))})")


if __name__ == "__main__":
    main()
