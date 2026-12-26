#!/usr/bin/env python3
"""Adds public text constants to `ios/src/apple/shared/sdk_constants.tsv`, as a running iPhone answers for them.

Run by developers after listing the public names Game Bridge lacks. A small program of ours looks each
name up on Apple's iPhone simulator and prints `TEXT library name value` lines; this puts the new ones in
the table, in order. Lines already in the table stay as they are.

Main parts, in order: path constants, the answer reader, and the command.

Usage: `python3 tools/add_ios_string_constants.py answers.txt`
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

TABLE_PATH = Path(__file__).resolve().parent.parent / "ios/src/apple/shared/sdk_constants.tsv"
# Swift-only and other systems' libraries, whose names clash with a game's own.
LEFT_OUT = ("libAWDSupportFramework", "libswift", "libTiSerialFlasher", "libate", "libBKDM")


def read_answers(path: Path) -> dict[str, str]:
    """The text of every constant the iPhone answered for."""
    texts: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        parts = line.split(" ", 3)
        if parts[0] == "TEXT" and len(parts) >= 3 and not parts[1].startswith(LEFT_OUT):
            texts[parts[2]] = parts[3].replace("\\n", "\n") if len(parts) == 4 else ""
    return texts


def main() -> int:
    """Adds the new texts and says how many there were."""
    if len(sys.argv) != 2:
        print(__doc__)
        return 1
    lines = TABLE_PATH.read_text(encoding="utf-8").splitlines()
    notes = [line for line in lines if not line or line.startswith("#")]
    rows = {line.split("\t")[0]: line for line in lines if line and not line.startswith("#")}
    added = {name: text for name, text in read_answers(Path(sys.argv[1])).items() if name not in rows}
    for name, text in added.items():
        rows[name] = f"{name}\tstring\t{json.dumps(text, ensure_ascii=False)}"
    TABLE_PATH.write_text("\n".join(notes + [rows[name] for name in sorted(rows)]) + "\n", encoding="utf-8")
    print(f"added {len(added)} texts, {len(rows)} constants in all")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
