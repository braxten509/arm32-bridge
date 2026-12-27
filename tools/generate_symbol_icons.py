#!/usr/bin/env python3
"""Generates `icons.tsv` beside the symbol names: the line drawings of the open icons those names stand for.

Run by developers when `ios/src/apple/graphics/drawing/symbols/names.tsv` gets another icon. The icons are
Tabler's (MIT, https://github.com/tabler/tabler-icons); the tool takes the unpacked `@tabler/icons` package.

A line of the table: the icon, its outlines and its filled shape, each a list of paths joined by `|`. A path has only
M, L, C and Z, in whole steps of a square of 960, counted from the point before.

Main parts, in order: reading a path, arcs as curves, writing a path, and the command.

Usage: `python3 tools/generate_symbol_icons.py TABLER_PACKAGE_FOLDER`
"""

from __future__ import annotations

import math
import re
import sys
from pathlib import Path

FOLDER = Path(__file__).resolve().parent.parent / "ios/src/apple/graphics/drawing/symbols"
STEPS = 40
PIECES = re.compile(r"[a-zA-Z]|[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?")
ARGUMENTS = {"M": 2, "L": 2, "H": 1, "V": 1, "C": 6, "S": 4, "Q": 4, "T": 2, "A": 7, "Z": 0}
Point = tuple[float, float]


def commands(path: str) -> list[tuple[str, list[float]]]:
    """The path's commands with their numbers; an arc's two flags may stick to what follows them."""
    found = []
    position = 0
    letter = ""
    while position < len(path):
        if path[position] in " ,\n\t":
            position += 1
            continue
        if path[position].isalpha():
            letter = path[position]
            position += 1
            if letter in "zZ":
                found.append((letter, []))
                continue
        numbers = []
        while len(numbers) < ARGUMENTS[letter.upper()]:
            while path[position] in " ,\n\t":
                position += 1
            if letter in "aA" and len(numbers) in (3, 4):
                numbers.append(float(path[position]))
                position += 1
                continue
            piece = PIECES.match(path, position)
            numbers.append(float(piece.group()))
            position = piece.end()
        found.append((letter, numbers))
        letter = {"m": "l", "M": "L"}.get(letter, letter)
    return found


def arc_curves(start: Point, numbers: list[float]) -> list[tuple[Point, Point, Point]]:
    """An arc of an ellipse as curves of a quarter turn at most (the SVG standard's own conversion)."""
    radius_x, radius_y, tilt, large, sweep, end_x, end_y = numbers
    radius_x, radius_y = abs(radius_x), abs(radius_y)
    end = (end_x, end_y)
    if start == end:
        return []
    if radius_x == 0 or radius_y == 0:
        return [(start, end, end)]
    cosine, sine = math.cos(math.radians(tilt)), math.sin(math.radians(tilt))
    half_x, half_y = (start[0] - end_x) / 2, (start[1] - end_y) / 2
    along, across = cosine * half_x + sine * half_y, cosine * half_y - sine * half_x
    stretch = (along / radius_x) ** 2 + (across / radius_y) ** 2
    if stretch > 1:
        radius_x, radius_y = radius_x * math.sqrt(stretch), radius_y * math.sqrt(stretch)
    below = (radius_x * across) ** 2 + (radius_y * along) ** 2
    part = math.sqrt(max(0.0, (radius_x * radius_y) ** 2 / below - 1))
    if large == sweep:
        part = -part
    middle_x, middle_y = part * radius_x * across / radius_y, -part * radius_y * along / radius_x
    center = (
        cosine * middle_x - sine * middle_y + (start[0] + end_x) / 2,
        sine * middle_x + cosine * middle_y + (start[1] + end_y) / 2,
    )
    first = math.atan2((across - middle_y) / radius_y, (along - middle_x) / radius_x)
    last = math.atan2((-across - middle_y) / radius_y, (-along - middle_x) / radius_x)
    turn = last - first
    if sweep and turn < 0:
        turn += math.tau
    elif not sweep and turn > 0:
        turn -= math.tau
    count = max(1, math.ceil(abs(turn) / (math.pi / 2) - 1e-6))
    step = turn / count
    reach = 4 / 3 * math.tan(step / 4)

    def place(x: float, y: float) -> Point:
        x, y = x * radius_x, y * radius_y
        return cosine * x - sine * y + center[0], sine * x + cosine * y + center[1]

    curves = []
    for number in range(count):
        begin, stop = first + number * step, first + (number + 1) * step
        curves.append(
            (
                place(math.cos(begin) - reach * math.sin(begin), math.sin(begin) + reach * math.cos(begin)),
                place(math.cos(stop) + reach * math.sin(stop), math.sin(stop) - reach * math.cos(stop)),
                place(math.cos(stop), math.sin(stop)),
            )
        )
    return curves


def plain(path: str) -> list[tuple[str, list[Point]]]:
    """The path in full coordinates with only M, L, C and Z."""
    made: list[tuple[str, list[Point]]] = []
    here = begin = handle = (0.0, 0.0)
    before = ""
    for letter, numbers in commands(path):
        kind = letter.upper()
        base = here if letter.islower() else (0.0, 0.0)
        if kind == "Z":
            made.append(("Z", []))
            here = begin
        elif kind == "A":
            end = [numbers[5] + base[0], numbers[6] + base[1]]
            made.extend(("C", list(curve)) for curve in arc_curves(here, numbers[:5] + end))
            here = (end[0], end[1])
        else:
            if kind == "H":
                points = [(numbers[0] + base[0], here[1])]
            elif kind == "V":
                points = [(here[0], numbers[0] + base[1])]
            else:
                points = [(x + base[0], y + base[1]) for x, y in zip(numbers[::2], numbers[1::2], strict=False)]
            if kind in "ST":
                follows = before in ("CS" if kind == "S" else "QT")
                turned = (2 * here[0] - handle[0], 2 * here[1] - handle[1]) if follows else here
                points.insert(0, turned)
            handle = points[-2] if len(points) > 1 else here
            if kind in "QT":
                control, end = points
                points = [
                    tuple(begin_at + 2 / 3 * (pull - begin_at) for begin_at, pull in zip(here, control, strict=False)),
                    tuple(end_at + 2 / 3 * (pull - end_at) for end_at, pull in zip(end, control, strict=False)),
                    end,
                ]
            made.append(({"M": "M"}.get(kind, "C" if len(points) == 3 else "L"), points))
            here = points[-1]
            if kind == "M":
                begin = here
        before = kind
    return made


def written(path: str) -> str:
    """The path in whole steps from the point before, as short as it goes."""
    text = ""
    here = begin = (0, 0)
    for letter, points in plain(path):
        text += letter
        if letter == "Z":
            here = begin
            continue
        numbers = ""
        spots = [(round(x * STEPS), round(y * STEPS)) for x, y in points]
        for spot in spots:
            for number in (spot[0] - here[0], spot[1] - here[1]):
                numbers += f"{number}" if number < 0 or not numbers else f" {number}"
        text += numbers
        here = spots[-1]
        if letter == "M":
            begin = here
    return text


def paths_of(file: Path) -> str:
    """The paths of one icon; the first one is only the empty square around it."""
    if not file.exists():
        return ""
    found = re.findall(r'<path (?![^>]*stroke="none")[^>]*?\bd="([^"]*)"', file.read_text())
    return "|".join(written(path) for path in found)


def main() -> None:
    icons = Path(sys.argv[1]) / "icons"
    wanted = set()
    for line in (FOLDER / "names.tsv").read_text().splitlines():
        if not line.startswith("#"):
            wanted.add(line.split("\t")[1])
    lines = [
        "# Tabler's icons (MIT, see docs/licenses/tabler_icons.txt), by tools/generate_symbol_icons.py: do not edit."
    ]
    for icon in sorted(wanted):
        kind, _, rest = icon.partition(":")
        if kind == "letter":
            continue
        if kind == "path":
            outlines, filled = "|".join(written(path) for path in rest.split("|")), ""
        else:
            outlines, filled = paths_of(icons / f"outline/{icon}.svg"), paths_of(icons / f"filled/{icon}.svg")
        if not outlines:
            sys.exit(f"no icon called {icon}")
        lines.append("\t".join((icon, outlines, filled)).rstrip("\t"))
    (FOLDER / "icons.tsv").write_text("\n".join(lines) + "\n")
    print(f"{len(lines) - 1} icons")


if __name__ == "__main__":
    main()
