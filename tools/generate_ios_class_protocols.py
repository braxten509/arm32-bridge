#!/usr/bin/env python3
"""Generates `ios/src/apple_objects/runtime/class_protocols.tsv` from the public headers of Apple's iPhone SDK.

Run by developers on a Mac with Xcode when Game Bridge gets new built-in classes. Swift's generic
types, `conformsToProtocol:` and `class_conformsToProtocol` need to know that a dictionary can be
copied or an image can be saved; the public headers say so at each `@interface`.

Main parts, in order: the patterns, reading every header, following protocols to the ones they
include, and the command.

Usage: `ssh MAC python3 - < tools/generate_ios_class_protocols.py > class_protocols.tsv`
"""

from __future__ import annotations

import re
import subprocess
from collections import defaultdict
from pathlib import Path

COMMENTS = re.compile(r"/\*.*?\*/|//[^\n]*", re.DOTALL)
# A protocol that is described, not only named ahead (`@protocol Name;`).
PROTOCOL = re.compile(r"@protocol\s+(\w+)\s*(?:<([^>]*)>)?\s*(?![\w\s,;<])")
BRACKETS = r"<(?:[^<>]|<[^<>]*>)*>"
# A class: its name, its own type names, its parent or the category's name, then its protocols.
CLASS = re.compile(rf"@interface\s+(\w+)\s*({BRACKETS})?\s*(\([^)]*\)|:\s*\w+)?((?:\s*{BRACKETS})*)")
WORD = re.compile(r"\w+")
ROOTS = ("NSObject", "NSProxy")

HEADING = """\
# The protocols Apple's built-in classes follow, from the public headers of the iPhone SDK, by
# tools/generate_ios_class_protocols.py.
#
# Columns: class, its protocols and all they include (a parent's are not repeated).
"""


def read_headers(sdk: Path) -> tuple[dict[str, set[str]], dict[str, set[str]]]:
    """Returns the names each protocol includes, and the words that follow each class name."""
    protocols: dict[str, set[str]] = defaultdict(set)
    classes: dict[str, set[str]] = defaultdict(set)
    folders = [sdk / "System/Library/Frameworks", sdk / "System/Library/SubFrameworks", sdk / "usr/include/objc"]
    for header in (path for folder in folders for path in folder.rglob("*.h")):
        text = COMMENTS.sub(" ", header.read_text(encoding="utf-8", errors="replace"))
        for name, included in PROTOCOL.findall(text):
            protocols[name].update(WORD.findall(included))
        for name, own_types, after_name, rest in CLASS.findall(text):
            classes[name].update(WORD.findall(rest if after_name else own_types))
    return protocols, classes


def with_included(names: set[str], protocols: dict[str, set[str]]) -> set[str]:
    """Returns the protocols among `names`, and every one those include."""
    found: set[str] = set()
    waiting = [name for name in names if name in protocols]
    while waiting:
        name = waiting.pop()
        if name not in found:
            found.add(name)
            waiting.extend(included for included in protocols[name] if included in protocols)
    return found


def main() -> None:
    """Prints the table for the newest iPhone SDK of this Mac."""
    command = ["xcrun", "--sdk", "iphoneos", "--show-sdk-path"]
    sdk = Path(subprocess.run(command, check=True, capture_output=True, text=True).stdout.strip())
    protocols, classes = read_headers(sdk)
    print(HEADING, end="")
    for name in sorted(classes):
        found = with_included(classes[name], protocols)
        # Every other class gets this one from its parent.
        if name not in ROOTS:
            found.discard("NSObject")
        if found:
            print(name, " ".join(sorted(found)), sep="\t")


if __name__ == "__main__":
    main()
