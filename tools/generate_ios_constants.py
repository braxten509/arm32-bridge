#!/usr/bin/env python3
"""Generates `ios/src/apple/shared/sdk_constants.tsv` from Apple's local iOS 6.1 binaries.

Run by developers whenever Apple's iOS 6.1 SDK constant coverage is refreshed. Reads
target symbol kinds from `ios/src/iphone_32bit/apple/generated.rs` and `tools/ios32_headers.py`,
extracts exact Apple ABI string and scalar values from the local iOS 6.1 simulator Mach-O
binaries (`~/.cache/apple-ref/ios61-sim`), and verifies handwritten constants match Apple.

Main parts, in order: path constants and curated post-iOS-6.1 string constants, target
symbol collection, Mach-O i386 binary parser, handwritten-constant mismatch checker, TSV
formatter, and CLI entry point.

Usage: `python3 tools/generate_ios_constants.py [sdk_path] [output.tsv]`
"""

from __future__ import annotations

import json
import re
import struct
import sys
from collections import Counter
from pathlib import Path

import ios32_headers

REPO_ROOT = Path(__file__).resolve().parent.parent
GENERATED_WRAPPERS_PATH = REPO_ROOT / "ios/src/iphone_32bit/apple/generated.rs"
APPLE_SOURCE_ROOT = REPO_ROOT / "ios/src/apple"
DEFAULT_OUTPUT_PATH = REPO_ROOT / "ios/src/apple/shared/sdk_constants.tsv"

MACH_MAGIC_32 = 0xFEEDFACE
MACH_HEADER_32_BYTES = 28
MACH_COMMAND_COUNT_OFFSET = 16
LOAD_COMMAND_HEADER_BYTES = 8
LOAD_COMMAND_SEGMENT_32 = 0x1
SEGMENT_32_HEADER_BYTES = 56
SEGMENT_32_SECTION_COUNT_OFFSET = 48
SECTION_32_ENTRY_BYTES = 68
SECTION_NAME_BYTES = 16
SECTION_FIELDS_OFFSET = 32
LOAD_COMMAND_SYMTAB = 0x2
SYMTAB_COMMAND_BYTES = 24
SYMTAB_FIELDS_OFFSET = 8
NLIST_32_BYTES = 12
CFSTRING_32_BYTES = 16
WORD_32_BYTES = 4
WORD_64_BYTES = 8
SIZE_32_BYTES = 8
SECTION_TYPE_MASK = 0xFF
SECTION_TYPE_ZEROFILL = 0x1
SYMBOL_TYPE_MASK = 0x0E
SYMBOL_TYPE_SECTION = 0x0E
SYMBOL_EXTERNAL_BIT = 0x01
SYMBOL_STAB_MASK = 0xE0
CFSTRING_UTF16_FLAG = 0x10

# Common iOS 7+ public string constants imported by late 32-bit `.ipa` games.
POST_IOS61_STRING_CONSTANTS = {
    "NSAttachmentAttributeName": "NSAttachment",
    "NSBaselineOffsetAttributeName": "NSBaselineOffset",
    "NSExpansionAttributeName": "NSExpansion",
    "NSLinkAttributeName": "NSLink",
    "NSObliquenessAttributeName": "NSObliqueness",
    "NSWritingDirectionAttributeName": "NSWritingDirection",
    "SKStoreProductParameterAffiliateToken": "at",
    "SKStoreProductParameterCampaignToken": "ct",
    "SKStoreProductParameterProviderToken": "pt",
    "UIApplicationOpenSettingsURLString": "app-settings:",
    "UIApplicationOpenURLOptionsAnnotationKey": "UIApplicationOpenURLOptionsAnnotationKey",
    "UIApplicationOpenURLOptionsSourceApplicationKey": "UIApplicationOpenURLOptionsSourceApplicationKey",
}

HEADER_COMMENT = """\
# Apple iOS 6.1 public string and scalar constants extracted from the local
# iPhoneSimulator 6.1 SDK Mach-O binaries by tools/generate_ios_constants.py.
#
# Columns: symbol, kind (string | f64 | u64 | u32 | usize | size), value.
# Strings are JSON-encoded; floating-point values are hex bit patterns or decimals.
"""


def collect_target_kinds(sdk_path: Path) -> dict[str, str]:
    """Builds `{symbol: kind}` from `generated.rs` plus SDK `extern` variable declarations."""
    targets: dict[str, str] = {}
    generated_text = GENERATED_WRAPPERS_PATH.read_text()
    match = re.search(r"fn register_constants\(\) \{(.*)\}", generated_text, re.S)
    if match:
        body = match.group(1)
        kind_names = (
            "object_constant",
            "u32_constant",
            "u64_constant",
            "double_constant",
            "float_constant",
            "word_constant",
            "bytes_constant",
            "struct_constant",
        )
        for block in re.finditer(r"for name in \[(.*?)\]\s*\{(.*?)\}", body, re.S):
            call_text = block.group(2)
            matched_kind = next((kind for kind in kind_names if kind in call_text), None)
            if not matched_kind:
                continue
            for symbol in re.findall(r'"([^"]+)"', block.group(1)):
                targets[symbol] = matched_kind
        for single in re.finditer(
            r"(object_constant|u32_constant|u64_constant|double_constant|float_constant|"
            r'word_constant|bytes_constant|struct_constant(?:::<[^>]+>)?)\(\s*"([^"]+)"',
            body,
        ):
            targets[single.group(2)] = single.group(1)

    index = ios32_headers.load_sdk_index(sdk_path)
    for node in index.root.get("inner", []):
        if node.get("kind") == "VarDecl" and node.get("storageClass") == "extern":
            symbol_name = node.get("name", "")
            if symbol_name and symbol_name not in targets:
                targets[symbol_name] = "object_constant"
    return targets


def collect_sdk_binaries(sdk_path: Path) -> list[Path]:
    """Lists public frameworks, sub-frameworks, `usr/lib`, and private frameworks in priority order."""
    binaries: list[Path] = []
    for root in (sdk_path / "System/Library/Frameworks", sdk_path / "System/Library/PrivateFrameworks"):
        if not root.is_dir():
            continue
        for framework_folder in sorted(root.glob("*.framework")):
            binary = framework_folder / framework_folder.stem
            if binary.is_file():
                binaries.append(binary)
            nested_root = framework_folder / "Frameworks"
            if nested_root.is_dir():
                for nested_folder in sorted(nested_root.glob("*.framework")):
                    nested_binary = nested_folder / nested_folder.stem
                    if nested_binary.is_file():
                        binaries.append(nested_binary)
        if root.name == "Frameworks":
            library_folder = sdk_path / "usr/lib"
            if library_folder.is_dir():
                for dylib in sorted(library_folder.glob("*.dylib")):
                    if dylib.is_file() and not dylib.is_symlink():
                        binaries.append(dylib)
    return binaries


def extract_constants(sdk_path: Path, targets: dict[str, str]) -> dict[str, tuple[str, str]]:
    """Extracts exact constant `(kind, encoded_value)` rows from iOS 6.1 Mach-O binaries."""
    extracted: dict[str, tuple[str, str]] = {}
    for binary_path in collect_sdk_binaries(sdk_path):
        _scan_macho_binary(binary_path, targets, extracted)

    for symbol_name, string_value in POST_IOS61_STRING_CONSTANTS.items():
        extracted.setdefault(symbol_name, ("string", json.dumps(string_value, ensure_ascii=False)))
    return extracted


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


def _scan_macho_binary(
    binary_path: Path,
    targets: dict[str, str],
    extracted: dict[str, tuple[str, str]],
) -> None:
    """Parses one 32-bit i386 simulator Mach-O binary and records matching target constants."""
    data = binary_path.read_bytes()
    if len(data) < MACH_HEADER_32_BYTES or struct.unpack_from("<I", data, 0)[0] != MACH_MAGIC_32:
        return
    command_count = struct.unpack_from("<I", data, MACH_COMMAND_COUNT_OFFSET)[0]
    cursor = MACH_HEADER_32_BYTES
    sections: list[tuple[str, str, int, int, int, int]] = []
    symbol_table: tuple[int, int, int, int] | None = None

    for _ in range(command_count):
        if cursor + LOAD_COMMAND_HEADER_BYTES > len(data):
            break
        command, command_size = struct.unpack_from("<II", data, cursor)
        if command_size < LOAD_COMMAND_HEADER_BYTES:
            break
        if command == LOAD_COMMAND_SEGMENT_32 and cursor + SEGMENT_32_HEADER_BYTES <= len(data):
            section_count = struct.unpack_from("<I", data, cursor + SEGMENT_32_SECTION_COUNT_OFFSET)[0]
            section_cursor = cursor + SEGMENT_32_HEADER_BYTES
            for _ in range(section_count):
                if section_cursor + SECTION_32_ENTRY_BYTES > len(data):
                    break
                section_name = (
                    data[section_cursor : section_cursor + SECTION_NAME_BYTES].split(b"\x00", 1)[0].decode("latin1")
                )
                segment_name = (
                    data[section_cursor + SECTION_NAME_BYTES : section_cursor + SECTION_FIELDS_OFFSET]
                    .split(b"\x00", 1)[0]
                    .decode("latin1")
                )
                address, size, offset, _, _, _, flags = struct.unpack_from(
                    "<IIIIIII", data, section_cursor + SECTION_FIELDS_OFFSET
                )
                sections.append((segment_name, section_name, address, size, offset, flags))
                section_cursor += SECTION_32_ENTRY_BYTES
        elif command == LOAD_COMMAND_SYMTAB and cursor + SYMTAB_COMMAND_BYTES <= len(data):
            symbol_table = struct.unpack_from("<IIII", data, cursor + SYMTAB_FIELDS_OFFSET)
        cursor += command_size

    if symbol_table is None:
        return
    symbol_offset, symbol_count, string_offset, _ = symbol_table
    cfstring_ranges = [(address, address + size) for _, name, address, size, _, _ in sections if name == "__cfstring"]

    for index in range(symbol_count):
        entry_offset = symbol_offset + index * NLIST_32_BYTES
        if entry_offset + NLIST_32_BYTES > len(data):
            break
        name_index, symbol_type, _, _, symbol_address = struct.unpack_from("<IBBHI", data, entry_offset)
        if (
            (symbol_type & SYMBOL_TYPE_MASK) != SYMBOL_TYPE_SECTION
            or not (symbol_type & SYMBOL_EXTERNAL_BIT)
            or (symbol_type & SYMBOL_STAB_MASK)
        ):
            continue
        name_start = string_offset + name_index
        name_end = data.find(b"\x00", name_start)
        if name_end <= name_start:
            continue
        raw_name = data[name_start:name_end].decode("ascii", errors="ignore")
        symbol_name = raw_name[1:] if raw_name.startswith("_") else raw_name
        if symbol_name not in targets or symbol_name in extracted:
            continue
        file_offset = _vm_to_initialized_offset(symbol_address, sections)
        if file_offset is None:
            continue
        decoded = _decode_constant(data, file_offset, targets[symbol_name], sections, cfstring_ranges)
        if decoded is not None:
            extracted[symbol_name] = decoded


def _vm_to_initialized_offset(
    address: int,
    sections: list[tuple[str, str, int, int, int, int]],
) -> int | None:
    """Translates a Mach-O virtual address into a file offset inside an initialized section."""
    for _, _, base, size, offset, flags in sections:
        if base <= address < base + size and (flags & SECTION_TYPE_MASK) != SECTION_TYPE_ZEROFILL:
            return offset + (address - base)
    return None


def _decode_constant(
    data: bytes,
    file_offset: int,
    target_kind: str,
    sections: list[tuple[str, str, int, int, int, int]],
    cfstring_ranges: list[tuple[int, int]],
) -> tuple[str, str] | None:
    """Decodes one target constant from Mach-O section bytes into `(tsv_kind, encoded_value)`."""
    if target_kind == "object_constant":
        if file_offset + WORD_32_BYTES > len(data):
            return None
        pointer = struct.unpack_from("<I", data, file_offset)[0]
        if not any(low <= pointer < high for low, high in cfstring_ranges):
            return None
        cfstring_offset = _vm_to_initialized_offset(pointer, sections)
        if cfstring_offset is None or cfstring_offset + CFSTRING_32_BYTES > len(data):
            return None
        _, flags, character_pointer, length = struct.unpack_from("<IIII", data, cfstring_offset)
        character_offset = _vm_to_initialized_offset(character_pointer, sections)
        if character_offset is None:
            return None
        if flags & CFSTRING_UTF16_FLAG:
            byte_length = length * 2
            if character_offset + byte_length > len(data):
                return None
            text = data[character_offset : character_offset + byte_length].decode("utf-16le")
        else:
            if character_offset + length > len(data):
                return None
            text = data[character_offset : character_offset + length].decode("utf-8", errors="replace")
        return ("string", json.dumps(text, ensure_ascii=False))

    if target_kind == "u32_constant" and file_offset + WORD_32_BYTES <= len(data):
        return ("u32", str(struct.unpack_from("<I", data, file_offset)[0]))
    if target_kind == "u64_constant" and file_offset + WORD_64_BYTES <= len(data):
        return ("u64", str(struct.unpack_from("<Q", data, file_offset)[0]))
    if target_kind == "word_constant" and file_offset + WORD_32_BYTES <= len(data):
        return ("usize", str(struct.unpack_from("<I", data, file_offset)[0]))
    if target_kind == "double_constant" and file_offset + WORD_64_BYTES <= len(data):
        bits = struct.unpack_from("<Q", data, file_offset)[0]
        return ("f64", f"0x{bits:016x}")
    if target_kind == "float_constant" and file_offset + WORD_32_BYTES <= len(data):
        widened = float(struct.unpack_from("<f", data, file_offset)[0])
        bits = struct.unpack("<Q", struct.pack("<d", widened))[0]
        return ("f64", f"0x{bits:016x}")
    if target_kind == "struct_constant::<Size>" and file_offset + SIZE_32_BYTES <= len(data):
        width_f32, height_f32 = struct.unpack_from("<ff", data, file_offset)
        width_bits = struct.unpack("<Q", struct.pack("<d", float(width_f32)))[0]
        height_bits = struct.unpack("<Q", struct.pack("<d", float(height_f32)))[0]
        return ("size", f"0x{width_bits:016x},0x{height_bits:016x}")
    return None


def main() -> None:
    """Runs constant extraction, validates handwritten values, and writes `sdk_constants.tsv`."""
    sdk_path = Path(sys.argv[1]) if len(sys.argv) > 1 else ios32_headers.DEFAULT_SDK_PATH
    output_path = Path(sys.argv[2]) if len(sys.argv) > 2 else DEFAULT_OUTPUT_PATH

    targets = collect_target_kinds(sdk_path)
    extracted = extract_constants(sdk_path, targets)
    mismatches = verify_handwritten_constants(extracted)
    if mismatches:
        details = "\n  ".join(mismatches)
        raise SystemExit(f"Handwritten constants disagree with Apple iOS 6.1 binaries:\n  {details}")

    output_path.write_text(format_tsv(extracted))
    counts = Counter(kind for kind, _ in extracted.values())
    print(f"Wrote {output_path} ({len(extracted)} constants: {dict(sorted(counts.items()))})")


if __name__ == "__main__":
    main()
