#!/usr/bin/env python3
"""Mach-O binary and `.ipa` archive inspection helpers for `tools/audit_ios_coverage.py`.

Used by `tools/audit_ios_coverage.py` to inspect `.ipa` bundles without running them on a
phone. Uses Python's `zipfile`, `plistlib`, `struct`, and `llvm-objdump` to read architectures,
encryption flags, linked frameworks, imported symbols, and referenced Objective-C selectors.

Main parts, in order: Mach-O header constants, `IpaBinaryInfo` record, public `inspect_ipa`
and `framework_name_from_dylib` helpers, and private Mach-O slice and `llvm-objdump` parsers.
"""

from __future__ import annotations

import plistlib
import re
import struct
import subprocess
import tempfile
import zipfile
from dataclasses import dataclass, field
from pathlib import Path

FAT_MAGIC_BIG_ENDIAN = 0xCAFEBABE
MACH_MAGIC_32 = 0xFEEDFACE
MACH_MAGIC_64 = 0xFEEDFACF
LOAD_COMMAND_SEGMENT_32 = 0x1
LOAD_COMMAND_SEGMENT_64 = 0x19
LOAD_COMMAND_ENCRYPTION_32 = 0x21
LOAD_COMMAND_ENCRYPTION_64 = 0x2C
CPU_TYPE_ARM = 12
CPU_TYPE_ARM64 = 0x0100000C
CPU_SUBTYPE_MASK = 0x00FFFFFF
MIN_MACHO_HEADER_SIZE = 16
FAT_HEADER_SIZE = 8
FAT_ARCH_COUNT_OFFSET = 4
FAT_ARCH_ENTRY_SIZE = 20
MACHO_CPU_OFFSET = 4
MACHO_NCMDS_OFFSET = 16
MACHO_HEADER_SIZE_32 = 28
MACHO_HEADER_SIZE_64 = 32
LOAD_COMMAND_HEADER_SIZE = 8
ENCRYPTION_COMMAND_MIN_SIZE = 20
ENCRYPTION_CRYPTID_OFFSET = 16
SEGMENT_32_HEADER_SIZE = 56
SEGMENT_64_HEADER_SIZE = 72
SEGMENT_VMADDR_OFFSET = 24
SEGMENT_64_NSECTS_OFFSET = 64
SECTION_32_ENTRY_SIZE = 68
SECTION_64_ENTRY_SIZE = 80
SECTION_NAME_LENGTH = 16
SECTION_ADDRESS_OFFSET = 32
SECTION_64_FILE_OFFSET = 48
POINTER_SIZE_32 = 4
POINTER_SIZE_64 = 8
MAX_SELECTOR_NAME_BYTES = 256
MIN_OBJDUMP_BIND_COLUMNS = 6
ARM_SUBTYPE_NAMES = {6: "armv6", 9: "armv7", 11: "armv7s"}
IGNORED_DYLIB_PREFIXES = ("@executable_path", "@loader_path", "@rpath")


@dataclass
class IpaBinaryInfo:
    """Raw Mach-O metadata, imports, and selectors extracted from one `.ipa` archive."""

    file_name: str
    executable: str
    bundle_identifier: str
    minimum_os: str
    sdk_name: str
    slices: list[str] = field(default_factory=list)
    analyzed_slice: str = ""
    encrypted: bool = False
    uses_swift: bool = False
    frameworks: list[str] = field(default_factory=list)
    imports: list[tuple[str, str, bool, bool]] = field(default_factory=list)
    referenced_selectors: set[str] = field(default_factory=set)
    error_message: str = ""


def inspect_ipa(ipa_path: Path) -> IpaBinaryInfo:
    """Extracts Info.plist metadata, Mach-O imports, and referenced selectors from one `.ipa`."""
    executable = ""
    bundle_identifier = ""
    minimum_os = ""
    sdk_name = ""
    try:
        with zipfile.ZipFile(ipa_path) as archive:
            plist_members = [
                member
                for member in archive.namelist()
                if member.startswith("Payload/") and member.count("/") == 2 and member.endswith(".app/Info.plist")
            ]
            if not plist_members:
                return IpaBinaryInfo(
                    file_name=ipa_path.name,
                    executable="",
                    bundle_identifier="",
                    minimum_os="",
                    sdk_name="",
                    error_message="missing Payload/*.app/Info.plist",
                )
            plist_member = plist_members[0]
            app_folder = plist_member.rsplit("/", 1)[0]
            info = plistlib.loads(archive.read(plist_member))
            executable = str(info.get("CFBundleExecutable", ""))
            bundle_identifier = str(info.get("CFBundleIdentifier", ""))
            minimum_os = str(info.get("MinimumOSVersion", ""))
            sdk_name = str(info.get("DTSDKName", ""))
            binary_member = f"{app_folder}/{executable}"
            if binary_member not in archive.namelist():
                return IpaBinaryInfo(
                    file_name=ipa_path.name,
                    executable=executable,
                    bundle_identifier=bundle_identifier,
                    minimum_os=minimum_os,
                    sdk_name=sdk_name,
                    error_message=f"missing executable {binary_member}",
                )
            binary_bytes = archive.read(binary_member)

        slices_info = _parse_macho_slices(binary_bytes)
        slice_names = [name for name, _, _ in slices_info]
        chosen_name, chosen_offset, chosen_size = _pick_slice(slices_info)
        if chosen_offset + chosen_size > len(binary_bytes):
            return IpaBinaryInfo(
                file_name=ipa_path.name,
                executable=executable,
                bundle_identifier=bundle_identifier,
                minimum_os=minimum_os,
                sdk_name=sdk_name,
                slices=slice_names,
                analyzed_slice=chosen_name,
                error_message="truncated Mach-O slice",
            )
        slice_bytes = binary_bytes[chosen_offset : chosen_offset + chosen_size]
        encrypted, referenced_selectors = _inspect_macho_slice(slice_bytes)

        with tempfile.NamedTemporaryFile(suffix=".macho") as temporary_binary:
            temporary_binary.write(slice_bytes)
            temporary_binary.flush()
            dylibs, imports = _run_objdump_imports(Path(temporary_binary.name))

        uses_swift = any("libswift" in dylib for dylib in dylibs)
        frameworks = sorted({framework_name_from_dylib(dylib) for dylib in dylibs if framework_name_from_dylib(dylib)})
        return IpaBinaryInfo(
            file_name=ipa_path.name,
            executable=executable,
            bundle_identifier=bundle_identifier,
            minimum_os=minimum_os,
            sdk_name=sdk_name,
            slices=slice_names,
            analyzed_slice=chosen_name,
            encrypted=encrypted,
            uses_swift=uses_swift,
            frameworks=frameworks,
            imports=imports,
            referenced_selectors=referenced_selectors,
        )
    except (
        zipfile.BadZipFile,
        OSError,
        KeyError,
        ValueError,
        struct.error,
        plistlib.InvalidFileException,
        subprocess.SubprocessError,
    ) as failure:
        return IpaBinaryInfo(
            file_name=ipa_path.name,
            executable=executable,
            bundle_identifier=bundle_identifier,
            minimum_os=minimum_os,
            sdk_name=sdk_name,
            error_message=str(failure) or failure.__class__.__name__,
        )


def framework_name_from_dylib(dylib_path: str) -> str:
    """Extracts a clean framework or library display name from a Mach-O load path."""
    match = re.search(r"/([A-Za-z0-9_]+)\.framework/", dylib_path)
    if match:
        return match.group(1)
    return Path(dylib_path).name


def _parse_macho_slices(binary_bytes: bytes) -> list[tuple[str, int, int]]:
    """Returns `[(arch_name, file_offset, size)]` for thin or universal Mach-O binaries."""
    if len(binary_bytes) < MIN_MACHO_HEADER_SIZE:
        return [("unknown", 0, len(binary_bytes))]
    big_magic = struct.unpack_from(">I", binary_bytes, 0)[0]
    if big_magic == FAT_MAGIC_BIG_ENDIAN:
        arch_count = struct.unpack_from(">I", binary_bytes, FAT_ARCH_COUNT_OFFSET)[0]
        slices: list[tuple[str, int, int]] = []
        for index in range(arch_count):
            offset = FAT_HEADER_SIZE + index * FAT_ARCH_ENTRY_SIZE
            if offset + FAT_ARCH_ENTRY_SIZE > len(binary_bytes):
                break
            cpu_type, cpu_subtype, slice_offset, slice_size, _ = struct.unpack_from(">IIIII", binary_bytes, offset)
            slices.append((_cpu_arch_name(cpu_type, cpu_subtype), slice_offset, slice_size))
        return slices or [("unknown", 0, len(binary_bytes))]

    little_magic = struct.unpack_from("<I", binary_bytes, 0)[0]
    if little_magic in (MACH_MAGIC_32, MACH_MAGIC_64):
        cpu_type, cpu_subtype = struct.unpack_from("<II", binary_bytes, MACHO_CPU_OFFSET)
        return [(_cpu_arch_name(cpu_type, cpu_subtype), 0, len(binary_bytes))]
    return [("unknown", 0, len(binary_bytes))]


def _cpu_arch_name(cpu_type: int, cpu_subtype: int) -> str:
    """Converts Mach-O CPU type and subtype integers to an Apple architecture name."""
    subtype_clean = cpu_subtype & CPU_SUBTYPE_MASK
    if cpu_type == CPU_TYPE_ARM64:
        return "arm64"
    if cpu_type == CPU_TYPE_ARM:
        return ARM_SUBTYPE_NAMES.get(subtype_clean, f"arm_{subtype_clean}")
    return f"cpu_{cpu_type}"


def _pick_slice(slices: list[tuple[str, int, int]]) -> tuple[str, int, int]:
    """Prefers 32-bit `armv7`/`armv7s`/`armv6` slices when auditing 32-bit compatibility."""
    for preferred in ("armv7", "armv7s", "armv6", "arm64"):
        for item in slices:
            if item[0] == preferred:
                return item
    return slices[0]


def _inspect_macho_slice(slice_bytes: bytes) -> tuple[bool, set[str]]:
    """Reads `cryptid` and referenced Objective-C selectors from one Mach-O slice."""
    if len(slice_bytes) < MACHO_HEADER_SIZE_64:
        return False, set()
    magic = struct.unpack_from("<I", slice_bytes, 0)[0]
    is_64 = magic == MACH_MAGIC_64
    if magic not in (MACH_MAGIC_32, MACH_MAGIC_64):
        return False, set()

    command_count = struct.unpack_from("<I", slice_bytes, MACHO_NCMDS_OFFSET)[0]
    cursor = MACHO_HEADER_SIZE_64 if is_64 else MACHO_HEADER_SIZE_32
    encrypted = False
    segments: list[tuple[int, int, int]] = []
    methname_section: tuple[int, int, int] | None = None
    selrefs_section: tuple[int, int, int] | None = None

    for _ in range(command_count):
        if cursor + LOAD_COMMAND_HEADER_SIZE > len(slice_bytes):
            break
        command, command_size = struct.unpack_from("<II", slice_bytes, cursor)
        if command_size < LOAD_COMMAND_HEADER_SIZE:
            break
        if command in (
            LOAD_COMMAND_ENCRYPTION_32,
            LOAD_COMMAND_ENCRYPTION_64,
        ) and cursor + ENCRYPTION_COMMAND_MIN_SIZE <= len(slice_bytes):
            cryptid = struct.unpack_from("<I", slice_bytes, cursor + ENCRYPTION_CRYPTID_OFFSET)[0]
            if cryptid != 0:
                encrypted = True
        elif command == LOAD_COMMAND_SEGMENT_32 and cursor + SEGMENT_32_HEADER_SIZE <= len(slice_bytes):
            vm_address, vm_size, file_offset, _, _, _, section_count = struct.unpack_from(
                "<IIIIIII", slice_bytes, cursor + SEGMENT_VMADDR_OFFSET
            )
            segments.append((vm_address, vm_size, file_offset))
            methname_section, selrefs_section = _scan_sections(
                slice_bytes,
                cursor + SEGMENT_32_HEADER_SIZE,
                section_count,
                False,
                methname_section,
                selrefs_section,
            )
        elif command == LOAD_COMMAND_SEGMENT_64 and cursor + SEGMENT_64_HEADER_SIZE <= len(slice_bytes):
            vm_address, vm_size, file_offset, _ = struct.unpack_from(
                "<QQQQ", slice_bytes, cursor + SEGMENT_VMADDR_OFFSET
            )
            section_count = struct.unpack_from("<I", slice_bytes, cursor + SEGMENT_64_NSECTS_OFFSET)[0]
            segments.append((vm_address, vm_size, file_offset))
            methname_section, selrefs_section = _scan_sections(
                slice_bytes,
                cursor + SEGMENT_64_HEADER_SIZE,
                section_count,
                True,
                methname_section,
                selrefs_section,
            )
        cursor += command_size

    selectors = _extract_selref_names(slice_bytes, segments, selrefs_section, methname_section, is_64)
    return encrypted, selectors


def _scan_sections(
    slice_bytes: bytes,
    section_cursor: int,
    section_count: int,
    is_64: bool,
    methname_section: tuple[int, int, int] | None,
    selrefs_section: tuple[int, int, int] | None,
) -> tuple[tuple[int, int, int] | None, tuple[int, int, int] | None]:
    """Scans Mach-O segment sections to locate `__objc_methname` and `__objc_selrefs`."""
    entry_size = SECTION_64_ENTRY_SIZE if is_64 else SECTION_32_ENTRY_SIZE
    for _ in range(section_count):
        if section_cursor + entry_size > len(slice_bytes):
            break
        section_name = (
            slice_bytes[section_cursor : section_cursor + SECTION_NAME_LENGTH].split(b"\x00", 1)[0].decode("latin1")
        )
        if is_64:
            section_address, section_size = struct.unpack_from(
                "<QQ", slice_bytes, section_cursor + SECTION_ADDRESS_OFFSET
            )
            section_offset = struct.unpack_from("<I", slice_bytes, section_cursor + SECTION_64_FILE_OFFSET)[0]
        else:
            section_address, section_size, section_offset = struct.unpack_from(
                "<III", slice_bytes, section_cursor + SECTION_ADDRESS_OFFSET
            )
        if section_name == "__objc_methname":
            methname_section = (section_address, section_size, section_offset)
        elif section_name == "__objc_selrefs":
            selrefs_section = (section_address, section_size, section_offset)
        section_cursor += entry_size
    return methname_section, selrefs_section


def _extract_selref_names(
    slice_bytes: bytes,
    segments: list[tuple[int, int, int]],
    selrefs_section: tuple[int, int, int] | None,
    methname_section: tuple[int, int, int] | None,
    is_64: bool,
) -> set[str]:
    """Reads selector strings referenced by `__DATA,__objc_selrefs` (or all `__objc_methname`)."""
    selectors: set[str] = set()
    if selrefs_section is not None:
        _, section_size, section_offset = selrefs_section
        step = POINTER_SIZE_64 if is_64 else POINTER_SIZE_32
        pack_format = "<Q" if is_64 else "<I"
        limit = min(section_offset + section_size, len(slice_bytes)) - step + 1
        for offset in range(section_offset, limit, step):
            pointer = struct.unpack_from(pack_format, slice_bytes, offset)[0]
            file_offset = _vm_to_file_offset(pointer, segments)
            if file_offset is None or file_offset >= len(slice_bytes):
                continue
            end_offset = slice_bytes.find(
                b"\x00", file_offset, min(file_offset + MAX_SELECTOR_NAME_BYTES, len(slice_bytes))
            )
            if end_offset > file_offset:
                text = slice_bytes[file_offset:end_offset].decode("ascii", errors="ignore")
                if text:
                    selectors.add(text)
    if not selectors and methname_section is not None:
        _, section_size, section_offset = methname_section
        chunk = slice_bytes[section_offset : section_offset + section_size]
        for raw_item in chunk.split(b"\x00"):
            if raw_item:
                text = raw_item.decode("ascii", errors="ignore")
                if text:
                    selectors.add(text)
    return selectors


def _vm_to_file_offset(vm_address: int, segments: list[tuple[int, int, int]]) -> int | None:
    """Translates a Mach-O virtual address into a file offset using parsed segment ranges."""
    for base, size, file_offset in segments:
        if base <= vm_address < base + size:
            return file_offset + (vm_address - base)
    return None


def _run_objdump_imports(binary_path: Path) -> tuple[list[str], list[tuple[str, str, bool, bool]]]:
    """Runs `llvm-objdump` once to read linked dylibs and bind/lazy-bind external imports."""
    output = subprocess.check_output(
        ["llvm-objdump", "--macho", "--dylibs-used", "--bind", "--lazy-bind", str(binary_path)],
        stderr=subprocess.DEVNULL,
    ).decode("utf-8", errors="replace")

    dylibs: list[str] = []
    imports: list[tuple[str, str, bool, bool]] = []
    mode = "dylibs"

    for line in output.splitlines():
        stripped = line.strip()
        if not stripped:
            continue
        if stripped == "Bind table:":
            mode = "bind"
            continue
        if stripped == "Lazy bind table:":
            mode = "lazy"
            continue
        if stripped.startswith("segment ") or stripped.endswith(":"):
            continue
        if mode == "dylibs":
            path_part = stripped.split(" (", 1)[0].strip()
            if path_part.startswith("/") and not path_part.startswith(IGNORED_DYLIB_PREFIXES):
                dylibs.append(path_part)
            continue

        parts = stripped.split()
        if len(parts) < MIN_OBJDUMP_BIND_COLUMNS:
            continue
        is_weak = parts[-1] == "(weak_import)"
        symbol_name = parts[-2] if is_weak else parts[-1]
        imports.append((symbol_name, parts[1], mode == "lazy", is_weak))

    return dylibs, imports
