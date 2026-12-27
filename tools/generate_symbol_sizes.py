#!/usr/bin/env python3
"""Generates `sizes.tsv` beside `names.tsv`: how large Apple's symbols are, exact to the pixel.

Used by developers when Apple's answers change. Writes a compact table read by
`ios/src/apple/graphics/drawing/symbols/sizes.rs`.

Reads two answer files of Apple's simulator, both with one `S` line per symbol and nine groups (small,
medium and large scale, each in the ultralight, regular and black weight): the exact one has width,
height and baseline in pixels at 3000 points and the widths at a dozen usual sizes; the other has the
side insets at 100 points.

Apple rounds the margins around a drawing and the drawing itself one by one. The widths at usual
sizes tell how wide the margins are: those are kept that give the same widths.

Main parts, in order: reading the answers, finding the margins, writing the table, and the command.

Usage: `python3 tools/generate_symbol_sizes.py EXACT_TXT INSETS_TXT [OUTPUT_TSV]` (needs numpy)
"""

from __future__ import annotations

import math
import sys
from multiprocessing import Pool
from pathlib import Path

import numpy

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUTPUT = ROOT / "ios/src/apple/graphics/drawing/symbols/sizes.tsv"
GROUP_COUNT = 9
MEASURED_POINTS = 3000
SIZES = (11, 13, 17, 19, 20, 22, 24, 28, 34, 40, 48, 60, 72, 100)
SHARES = numpy.array(SIZES) / MEASURED_POINTS
# Most symbols have one of these margins on both sides, by scale: the usual one, the one also above and below, none.
KNOWN_MARGINS = {"u": (879, 1121, 1448), "e": (615, 785, 1013), "0": (0, 0, 0)}
# So many of the dozen widths must fit for a known margin to be taken.
ENOUGH = 13
# Keeps a sum that is whole but for the last digit from being rounded up.
TINY = 1e-3

Case = tuple[int, int, tuple[int, ...]]


def read_groups(path: Path) -> dict[str, list[str]]:
    """Reads the nine groups of every `S` line by symbol name."""
    found: dict[str, list[str]] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        parts = line.split(" | ")
        if line.startswith("S ") and len(parts) == GROUP_COUNT + 1:
            found[parts[0][2:].strip()] = [part.strip() for part in parts[1:]]
    return found


def width_at(width: int, left: float, right: float, share: float) -> int:
    """Returns the width in pixels of a symbol with these margins at a share of the measured size."""
    drawn = math.ceil((width - left - right) * share - TINY)
    return math.floor(left * share + 0.5) + drawn + math.floor(right * share + 0.5)


def margin_text(case: Case) -> str:
    """Finds the margins of one symbol: a known letter, one number for both sides, or `left/right`."""
    scale, width, widths = case
    fitting = {
        letter: sum(
            width_at(width, side[scale], side[scale], share) == seen for share, seen in zip(SHARES, widths, strict=True)
        )
        for letter, side in KNOWN_MARGINS.items()
    }
    known = max(fitting, key=fitting.__getitem__)
    if fitting[known] == len(widths):
        return known
    steps = numpy.arange(-600, 2600, 5)
    left, right = (side.ravel() for side in numpy.meshgrid(steps, steps, indexing="ij"))
    is_ordered = left <= right
    left, right = left[is_ordered], right[is_ordered]
    rounded = numpy.floor(left[:, None] * SHARES + 0.5) + numpy.floor(right[:, None] * SHARES + 0.5)
    drawn = numpy.ceil((width - left - right)[:, None] * SHARES - TINY)
    hits = (rounded + drawn == numpy.array(widths)).sum(axis=1)
    best = int(hits.max())
    if fitting[known] >= min(best, ENOUGH):
        return known
    places = numpy.flatnonzero(hits == best)
    apart = (right - left)[places]
    places = places[apart == apart.min()]
    place = places[len(places) // 2]
    if left[place] == right[place]:
        return str(left[place])
    return f"{left[place]}/{right[place]}"


def inset_text(groups: list[str]) -> str:
    """Formats the side insets that aren't zero as `group:left,right`, in thirds of a point at 100 points."""
    items = []
    for index, group in enumerate(groups):
        left, right = (round(float(number) * 3) for number in group.split()[3:5])
        if left or right:
            items.append(f"{index}:{left},{right}")
    return " ".join(items)


def size_text(sizes: list[tuple[int, ...]]) -> str:
    """Formats width, height and baseline of nine groups, each weight as the difference to the lighter one."""
    numbers: list[int] = []
    for index, size in enumerate(sizes):
        lighter = sizes[index - 1] if index % 3 else (0, 0, 0)
        numbers.extend(own - other for own, other in zip(size, lighter, strict=True))
    return " ".join(map(str, numbers))


def shared_prefix(first: str, second: str) -> int:
    """Returns how many leading letters `first` and `second` share."""
    limit = min(len(first), len(second))
    index = 0
    while index < limit and first[index] == second[index]:
        index += 1
    return index


def make_rows(exact: dict[str, list[str]], insets: dict[str, list[str]]) -> dict[str, str]:
    """Makes the row of every symbol: sizes, margins and side insets, parted by tabs."""
    parsed = {
        name: [
            (tuple(map(int, size.split())), tuple(map(int, widths.split())))
            for size, widths in (group.split(":") for group in groups)
        ]
        for name, groups in exact.items()
    }
    cases = sorted(
        {(index // 3, size[0], seen) for groups in parsed.values() for index, (size, seen) in enumerate(groups)}
    )
    with Pool(6) as pool:
        margins = {}
        for index, (case, text) in enumerate(zip(cases, pool.imap(margin_text, cases, 40), strict=True)):
            margins[case] = text
            if index % 1000 == 0:
                print(f"{index} of {len(cases)} margins", flush=True)
    rows = {}
    for name, groups in parsed.items():
        texts = [margins[(index // 3, size[0], seen)] for index, (size, seen) in enumerate(groups)]
        margin = texts[0] if len(set(texts)) == 1 and texts[0] in KNOWN_MARGINS else " ".join(texts)
        parts = [size_text([size for size, _ in groups]), margin]
        side = inset_text(insets[name]) if name in insets else ""
        rows[name] = "\t".join([*parts, side] if side else parts)
    return rows


def write_table(rows: dict[str, str], output: Path) -> int:
    """Writes each different row once, then the sorted names with their rows; returns the number of rows."""
    names = sorted(rows)
    places: dict[str, int] = {}
    for name in names:
        places.setdefault(rows[name], len(places))
    lines = [
        "# Sizes of Apple's symbols in pixels at 3000 points on a 3x screen, made by tools/generate_symbol_sizes.py.",
        "# Rows: 3 scales x 3 weights x (width height baseline), each weight as the difference to the lighter one;",
        "# then the side margins (u usual, e as above and below, 0 none, or numbers), then side insets at 100 points.",
        "# Names: shared letters with the name before, the rest, the row.",
        *places,
        "---",
    ]
    previous = ""
    for name in names:
        prefix = shared_prefix(previous, name)
        lines.append(f"{prefix}\t{name[prefix:]}\t{places[rows[name]]}")
        previous = name
    output.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return len(places)


def main() -> None:
    """Reads Apple's answers and writes the table."""
    exact, insets = (read_groups(Path(path)) for path in sys.argv[1:3])
    output = Path(sys.argv[3]) if len(sys.argv) > 3 else DEFAULT_OUTPUT
    count = write_table(make_rows(exact, insets), output)
    print(f"Wrote {output}: {len(exact)} symbols, {count} different rows, {output.stat().st_size} bytes")


if __name__ == "__main__":
    main()
