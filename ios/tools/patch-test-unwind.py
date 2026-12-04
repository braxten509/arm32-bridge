#!/usr/bin/env python3
"""Patches unwind tables inside a linked arm64 Mach-O test binary.

Used by `ios/tools/build-cxx-test.sh` to create exception-unwinding edge cases in `ios/cxxrt/test/throw_test`.
Uses only Python's standard `pathlib`, `struct`, and `sys` modules to edit `__unwind_info` and `__eh_frame`.

Commands:
  - `zero-compact BINARY SYMBOL`: clears the function's `__unwind_info` entry (encoding 0), forcing
    a DWARF FDE lookup in `__eh_frame` as for code linked with `-no_compact_unwind`.
  - `break-fde BINARY SYMBOL`: points the CIE pointer of the function's FDE far outside `__eh_frame`
    so an unwinder must skip a malformed record.

Main parts, in order: Mach-O and DWARF constants, the `MachO` reader/writer, `zero_compact`,
`break_fde`, `cie_address_encoding`, and `main`.
"""

import struct
import sys
from pathlib import Path

MACHO_MAGIC_64 = 0xFEEDFACF
MACHO_HEADER_SIZE = 32
LOAD_COMMAND_SEGMENT_64 = 0x19
LOAD_COMMAND_SYMTAB = 0x2
SEGMENT_HEADER_SIZE = 72
SECTION_HEADER_SIZE = 80
SYMTAB_ENTRY_SIZE = 16
UNWIND_REGULAR_PAGE_KIND = 2
COMPRESSED_OFFSET_MASK = 0xFFFFFF
COMPRESSED_INDEX_SHIFT = 24
BROKEN_CIE_POINTER = 0x7FFFFFF0
DW_EH_PE_FORMAT_MASK = 0x0F
DW_EH_PE_RELATIVE_MASK = 0x70
DW_EH_PE_PCREL = 0x10
DW_EH_PE_ABSPTR = 0x00
LEB128_CONTINUATION_BIT = 0x80
PERSONALITY_POINTER_SIZES = {0x0: 8, 0xB: 4, 0x3: 4}


class MachO:
    """Minimal 64-bit Mach-O parser and in-place binary writer."""

    def __init__(self, path: str) -> None:
        self.path = Path(path)
        self.data = bytearray(self.path.read_bytes())
        assert self.u32(0) == MACHO_MAGIC_64, "not a 64-bit Mach-O"
        self.text_address: int | None = None
        self.sections: dict[str, tuple[int, int, int]] = {}  # name -> (address, file offset, size)
        symbols = None
        offset = MACHO_HEADER_SIZE
        for _ in range(self.u32(16)):
            command, size = self.u32(offset), self.u32(offset + 4)
            if command == LOAD_COMMAND_SEGMENT_64:
                if self.data[offset + 8 : offset + 24].rstrip(b"\0") == b"__TEXT":
                    self.text_address = self.u64(offset + 24)
                for i in range(self.u32(offset + 64)):
                    section = offset + SEGMENT_HEADER_SIZE + i * SECTION_HEADER_SIZE
                    name = self.data[section : section + 16].rstrip(b"\0").decode()
                    self.sections[name] = (self.u64(section + 32), self.u32(section + 48), self.u64(section + 40))
            elif command == LOAD_COMMAND_SYMTAB:
                symbols = (self.u32(offset + 8), self.u32(offset + 12), self.u32(offset + 16))
            offset += size
        assert self.text_address is not None and symbols is not None
        self.symbols = symbols

    def u32(self, offset: int) -> int:
        return struct.unpack_from("<I", self.data, offset)[0]

    def u64(self, offset: int) -> int:
        return struct.unpack_from("<Q", self.data, offset)[0]

    def address_of(self, symbol: str) -> int:
        table_offset, count, strings = self.symbols
        for i in range(count):
            entry = table_offset + i * SYMTAB_ENTRY_SIZE
            name_offset = strings + self.u32(entry)
            if self.data[name_offset : self.data.index(b"\0", name_offset)].decode() == symbol:
                return self.u64(entry + 8)
        sys.exit(f"no symbol {symbol}")

    def save(self) -> None:
        self.path.write_bytes(self.data)


def zero_compact(image: MachO, symbol: str) -> None:
    """Clears `symbol`'s compact unwind encoding in `__unwind_info` to 0."""
    data, u32 = image.data, image.u32
    assert image.text_address is not None
    target = image.address_of(symbol) - image.text_address
    unwind_offset = image.sections["__unwind_info"][1]  # the section's own offsets count from here
    common, common_count = u32(unwind_offset + 4), u32(unwind_offset + 8)
    index, index_count = unwind_offset + u32(unwind_offset + 20), u32(unwind_offset + 24)
    for i in range(index_count - 1):
        first = u32(index + i * 12)
        page = unwind_offset + u32(index + i * 12 + 4)
        if not first <= target < u32(index + (i + 1) * 12):
            continue
        entries = page + struct.unpack_from("<H", data, page + 4)[0]
        entry_count = struct.unpack_from("<H", data, page + 6)[0]
        if u32(page) == UNWIND_REGULAR_PAGE_KIND:  # regular page: (function offset, encoding)
            for entry_index in range(entry_count):
                if u32(entries + entry_index * 8) == target:
                    struct.pack_into("<I", data, entries + entry_index * 8 + 4, 0)
                    return
        else:  # compressed page: an encoding index per function
            encodings = page + struct.unpack_from("<H", data, page + 8)[0]
            for entry_index in range(entry_count):
                entry = u32(entries + entry_index * 4)
                if first + (entry & COMPRESSED_OFFSET_MASK) == target:
                    which = entry >> COMPRESSED_INDEX_SHIFT
                    encoding_offset = (
                        unwind_offset + common + which * 4
                        if which < common_count
                        else encodings + (which - common_count) * 4
                    )
                    users = sum(
                        1
                        for other_index in range(entry_count)
                        if u32(entries + other_index * 4) >> COMPRESSED_INDEX_SHIFT == which
                    )
                    assert users == 1, f"{symbol}'s encoding is shared"
                    struct.pack_into("<I", data, encoding_offset, 0)
                    return
        sys.exit(f"{symbol} has no entry")
    sys.exit(f"{symbol} is not covered by __unwind_info")


def break_fde(image: MachO, symbol: str) -> None:
    """Corrupts `symbol`'s FDE CIE pointer in `__eh_frame`.

    Supports only the FDE layout written by `ld64.lld`: a `"zR"` or `"zPLR"` CIE using `pcrel`
    `absptr` or `sdata4` addresses.
    """
    target = image.address_of(symbol)
    address, start, size = image.sections["__eh_frame"]
    offset = start
    while offset < start + size:
        length, cie_id = image.u32(offset), image.u32(offset + 4)
        if length == 0:
            break
        if cie_id != 0:
            encoding = cie_address_encoding(image, offset + 4 - cie_id)
            field = offset + 8
            value = struct.unpack_from(
                "<q" if encoding & DW_EH_PE_FORMAT_MASK == DW_EH_PE_ABSPTR else "<i",
                image.data,
                field,
            )[0]
            assert encoding & DW_EH_PE_RELATIVE_MASK == DW_EH_PE_PCREL, "not a pcrel address"
            if address + (field - start) + value == target:
                struct.pack_into("<I", image.data, offset + 4, BROKEN_CIE_POINTER)
                return
        offset += 4 + length
    sys.exit(f"{symbol} has no FDE")


def cie_address_encoding(image: MachO, cie_offset: int) -> int:
    """Returns the DWARF FDE pointer-encoding byte from a CIE augmentation record."""
    augmentation = image.data[cie_offset + 9 : image.data.index(b"\0", cie_offset + 9)].decode()
    offset = cie_offset + 10 + len(augmentation)
    for _ in range(3):  # code alignment, data alignment, return address column
        while image.data[offset] & LEB128_CONTINUATION_BIT:
            offset += 1
        offset += 1
    assert augmentation.startswith("z")
    while image.data[offset] & LEB128_CONTINUATION_BIT:  # augmentation data length
        offset += 1
    offset += 1
    for letter in augmentation[1:]:
        if letter == "R":
            return image.data[offset]
        if letter == "P":
            offset += 1 + PERSONALITY_POINTER_SIZES[image.data[offset] & DW_EH_PE_FORMAT_MASK]
        elif letter == "L":
            offset += 1
    sys.exit("CIE without an address encoding")


def main() -> None:
    """Dispatches `zero-compact` or `break-fde` and writes the patched binary back to disk."""
    command, binary, name = sys.argv[1:4]
    image = MachO(binary)
    {"zero-compact": zero_compact, "break-fde": break_fde}[command](image, name)
    image.save()


if __name__ == "__main__":
    main()
