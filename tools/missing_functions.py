#!/usr/bin/env python3
"""Collects the lists of missing functions that games left on the phone, and shows what is still missing.

Run by developers with the phone connected over adb. Game Bridge writes the lists itself while games
run (`src/engine/missing_list.rs`): one for all iPhone games in Download/Game Bridge/logs, and one in
each converted Android game's own folder. This script only reads from the phone.

Usage: missing_functions.py [list files on the PC...]   (no files: reads them from the phone)

Names the project's source has gained since a list was written are left out, and so are names a game
never used and no longer lists as missing on the last day it ran. Uses only the Python standard
library and `adb`.

Main parts, in order: where the lists are, reading them, dropping what is there by now, and the report.
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

PROJECT = Path(__file__).resolve().parent.parent
LISTS_ON_PHONE = (
    "'/sdcard/Download/Game Bridge/logs/missing-functions.txt' /sdcard/Android/data/*/files/missing-functions.txt"
)
SOURCE_FOLDERS = ("src", "ios/src")
COLUMNS = 8
STATE_ORDER = {"used": 0, "needed": 1, "optional": 2}


def lists_from_phone() -> str:
    """Return the text of every list on the connected phone."""
    result = subprocess.run(
        ["adb", "shell", f"cat {LISTS_ON_PHONE} 2>/dev/null"], capture_output=True, text=True, check=False
    )
    if result.returncode != 0 and not result.stdout:
        sys.exit(f"no list found on the phone (or no phone connected): {result.stderr.strip()}")
    return result.stdout


def names_in_source() -> set[str]:
    """Return every quoted name in the project's Rust code."""
    names: set[str] = set()
    for folder in SOURCE_FOLDERS:
        for path in (PROJECT / folder).rglob("*.rs"):
            if not path.name.endswith("_tests.rs"):
                names.update(re.findall(r'"([A-Za-z_][\w$.]*)"', path.read_text(encoding="utf-8")))
    return names


def main() -> None:
    """Print the names still missing, the ones games really used first."""
    files = sys.argv[1:]
    text = "\n".join(Path(name).read_text(encoding="utf-8") for name in files) if files else lists_from_phone()
    present = names_in_source()
    rows: list[list[str]] = []
    for line in text.splitlines():
        cells = line.split("\t")
        if len(cells) == COLUMNS and cells[3] in STATE_ORDER and cells[2] not in present:
            rows.append(cells)
    last_day: dict[str, str] = {}
    for cells in rows:
        last_day[cells[0]] = max(last_day.get(cells[0], ""), cells[6])
    rows = [cells for cells in rows if cells[3] == "used" or cells[6] == last_day[cells[0]]]
    rows.sort(key=lambda cells: (STATE_ORDER[cells[3]], -int(cells[4]), cells[2], cells[0]))
    for game, kind, name, state, calls, first_seen, _last_seen, called_from in rows:
        print(f"{state:8} {calls:>8}  {kind:8} {name}  [{game}, since {first_seen}] {called_from}")
    print(f"{len(rows)} still missing")


if __name__ == "__main__":
    main()
