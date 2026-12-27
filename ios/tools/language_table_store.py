#!/usr/bin/env python3
"""Shared binary encoding, `GBLD` block storage, and pinned source checks for language tables.

Used by `generate_language_tables.py`, `language_calendar_tables.py`,
`language_number_tables.py`, and `language_name_tables.py`.

Uses `brotli`, `json`, `struct`, and the pinned CLDR 46.0.0 JSON tree under `CLDR_ROOT`.

Main parts, in order: pinned source versions and shared constants, input verification, binary
encoders, `GBLD` block writer, and CLDR parent-locale chain helpers.
"""

import json
import struct
from pathlib import Path

import brotli

EXPECTED_CLDR_VERSION = "46.0.0"
EXPECTED_ICU_VERSION = (78, 3, 0, 0)
EXPECTED_TZDATA_PREFIX = "2026f"

CLDR_ROOT = Path("/home/braxtenchenay/.cache/ipa-inspect/cldr-46")
TZDATA_ROOT = Path("/usr/share/zoneinfo")
REPO_ROOT = Path(__file__).resolve().parents[2]
OUTPUT_FOLDER = REPO_ROOT / "ios/src/apple/core_data/language_data"

REQUIRED_CLDR_PACKAGES = [
    "cldr-core",
    "cldr-dates-full",
    "cldr-numbers-full",
    "cldr-localenames-full",
    "cldr-cal-buddhist-full",
    "cldr-cal-chinese-full",
    "cldr-cal-hebrew-full",
    "cldr-cal-islamic-full",
    "cldr-cal-japanese-full",
    "cldr-cal-persian-full",
]

MAGIC_HEADER = b"GBLD"
FORMAT_VERSION = 1
TARGET_BLOCK_BYTES = 96 * 1024
BROTLI_QUALITY = 11
SUPPRESSED_SENTINEL = "\x01"
PLURAL_CATEGORIES = {"zero": 0, "one": 1, "two": 2, "few": 3, "many": 4, "other": 5}


def verify_cldr_sources(cldr_root: Path = CLDR_ROOT) -> None:
    """Verifies that every required CLDR JSON package exists and matches `EXPECTED_CLDR_VERSION`."""
    if not cldr_root.is_dir():
        raise RuntimeError(
            f"Missing CLDR {EXPECTED_CLDR_VERSION} directory at {cldr_root}; "
            "install the pinned CLDR JSON release before regenerating tables."
        )
    for package_name in REQUIRED_CLDR_PACKAGES:
        package_file = cldr_root / package_name / "package.json"
        if not package_file.is_file():
            raise RuntimeError(f"Missing required CLDR package file: {package_file}")
        metadata = json.loads(package_file.read_text(encoding="utf-8"))
        version = metadata.get("version")
        if version != EXPECTED_CLDR_VERSION:
            raise RuntimeError(
                f"CLDR package {package_name} has version {version!r}, expected {EXPECTED_CLDR_VERSION!r}"
            )


def verify_tzdata_sources(tzdata_root: Path = TZDATA_ROOT) -> str:
    """Verifies `zone1970.tab` and `tzdata.zi` exist under `tzdata_root` and match the pinned release."""
    zone_tab = tzdata_root / "zone1970.tab"
    if not zone_tab.is_file():
        raise RuntimeError(f"Missing required IANA zone territory table: {zone_tab}")
    tzdata_file = tzdata_root / "tzdata.zi"
    if not tzdata_file.is_file():
        raise RuntimeError(f"Missing required IANA tzdata version file: {tzdata_file}")
    first_line = tzdata_file.read_text(encoding="utf-8").splitlines()[0].strip()
    if not first_line.startswith("# version "):
        raise RuntimeError(f"Unexpected header in {tzdata_file}: {first_line!r}")
    version = first_line.removeprefix("# version ").strip()
    if not version.startswith(EXPECTED_TZDATA_PREFIX):
        raise RuntimeError(
            f"IANA tzdata at {tzdata_root} has version {version!r}, expected prefix {EXPECTED_TZDATA_PREFIX!r}"
        )
    return version


def read_json(relative_path: str, cldr_root: Path = CLDR_ROOT) -> dict:
    """Reads one JSON file under `cldr_root`."""
    with (cldr_root / relative_path).open("r", encoding="utf-8") as handle:
        return json.load(handle)


def encode_varint(number: int) -> bytes:
    """Encodes an unsigned integer using LEB128."""
    chunks = bytearray()
    remaining = number
    while True:
        piece = remaining & 0x7F
        remaining >>= 7
        if remaining:
            chunks.append(piece | 0x80)
        else:
            chunks.append(piece)
            return bytes(chunks)


def encode_text(text: str) -> bytes:
    """Encodes a length-prefixed UTF-8 string."""
    encoded = text.encode("utf-8")
    return encode_varint(len(encoded)) + encoded


def encode_string_map(mapping: dict[str, str]) -> bytes:
    """Encodes a sorted string-to-string dictionary."""
    output = bytearray(encode_varint(len(mapping)))
    for key in sorted(mapping):
        output += encode_text(key)
        output += encode_text(mapping[key])
    return bytes(output)


def write_block_store(path: Path, records: dict[str, bytes]) -> tuple[int, int]:
    """Packs `locale -> payload` records into alphabetically grouped Brotli blocks (`GBLD`)."""
    sorted_tags = sorted(tag for tag, payload in records.items() if payload)
    blocks: list[bytearray] = []
    index_entries: list[tuple[str, int, int, int]] = []
    current_block = bytearray()
    block_index = 0
    for tag in sorted_tags:
        payload = records[tag]
        if current_block and len(current_block) + len(payload) > TARGET_BLOCK_BYTES:
            blocks.append(current_block)
            current_block = bytearray()
            block_index += 1
        offset = len(current_block)
        current_block += payload
        index_entries.append((tag, block_index, offset, len(payload)))
    if current_block:
        blocks.append(current_block)

    header = bytearray()
    header += MAGIC_HEADER
    header += struct.pack("<HHH", FORMAT_VERSION, len(index_entries), len(blocks))
    for tag, block_id, offset, length in index_entries:
        tag_bytes = tag.encode("utf-8")
        header += struct.pack("<B", len(tag_bytes))
        header += tag_bytes
        header += struct.pack("<HII", block_id, offset, length)

    compressed_blocks = [brotli.compress(bytes(block), quality=BROTLI_QUALITY) for block in blocks]
    payload_offset = len(header) + len(blocks) * 12
    block_table = bytearray()
    for raw_block, packed in zip(blocks, compressed_blocks, strict=True):
        block_table += struct.pack("<III", payload_offset, len(packed), len(raw_block))
        payload_offset += len(packed)

    full_bytes = bytes(header) + bytes(block_table) + b"".join(compressed_blocks)
    path.write_bytes(full_bytes)
    raw_total = sum(len(block) for block in blocks)
    return len(full_bytes), raw_total


def parent_of(locale: str, overrides: dict[str, str]) -> str | None:
    """Returns the CLDR parent locale tag of `locale`, or `None` for `und`."""
    if locale in ("und", "root"):
        return None
    if locale in overrides:
        return overrides[locale]
    if "-" in locale:
        return locale.rsplit("-", 1)[0]
    return "und"


def nearest_parent(locale: str, available: set[str], overrides: dict[str, str]) -> str | None:
    """Walks `parent_of` until a locale present in `available` is reached."""
    cursor = parent_of(locale, overrides)
    while cursor is not None:
        if cursor in available:
            return cursor
        cursor = parent_of(cursor, overrides)
    return None
