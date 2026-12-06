#!/usr/bin/env python3
"""Loads Apple's local iOS 6.1 SDK headers through Clang's JSON AST for 32-bit code generators.

Used by `tools/generate_ios32_selectors.py` and `tools/generate_ios32_wrappers.py` to inspect
Objective-C methods, C functions, structs, typedefs, and global data symbols. Uses `clang` with
the local iOS 6.1 simulator SDK (`~/.cache/apple-ref/ios61-sim`).

Main parts, in order: SDK framework list and path constants, `SdkIndex` (AST loading and lookup
tables), typedef/record inspection helpers, and Objective-C armv7 type encoding conversion.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
from dataclasses import dataclass, field
from pathlib import Path

DEFAULT_SDK_PATH = Path.home() / ".cache/apple-ref/ios61-sim"

# Non-iOS or macOS-kernel umbrella frameworks in the simulator SDK that are skipped.
SKIPPED_FRAMEWORKS = {
    "ApplicationServices",
    "CoreServices",
    "DiskArbitration",
    "IOKit",
    "Kernel",
}

# Public iOS 6.1 headers not pulled in by their framework umbrella header.
EXTRA_IMPORTS = [
    "#import <CoreVideo/CVHostTime.h>",
    "#import <Security/SecureTransport.h>",
    "#import <SystemConfiguration/CaptiveNetwork.h>",
    "#import <UIKit/UIGestureRecognizerSubclass.h>",
    "#import <CommonCrypto/CommonCrypto.h>",
    "#import <CommonCrypto/CommonKeyDerivation.h>",
]

QUALIFIER_PATTERN = re.compile(
    r"\b(?:const|volatile|restrict|__strong|__weak|__autoreleasing|__unsafe_unretained|"
    r"__nullable|__nonnull|_Nullable|_Nonnull|_Null_unspecified|__kindof|in|out|inout|bycopy|byref|oneway)\b"
)
ARRAY_SUFFIX_PATTERN = re.compile(r"^(.*)\[(\d+)\]$")
OBJECT_PROTOCOL_PATTERN = re.compile(r"<\s*[^<>]+\s*>")

# Basic C scalar types mapped to armv7 Objective-C type encoding codes.
SCALAR_ENCODINGS = {
    "void": "v",
    "char": "c",
    "signed char": "c",
    "unsigned char": "C",
    "short": "s",
    "short int": "s",
    "signed short": "s",
    "signed short int": "s",
    "unsigned short": "S",
    "unsigned short int": "S",
    "int": "i",
    "signed": "i",
    "signed int": "i",
    "unsigned": "I",
    "unsigned int": "I",
    "long": "i",
    "long int": "i",
    "signed long": "i",
    "signed long int": "i",
    "unsigned long": "I",
    "unsigned long int": "I",
    "long long": "q",
    "long long int": "q",
    "signed long long": "q",
    "signed long long int": "q",
    "unsigned long long": "Q",
    "unsigned long long int": "Q",
    "float": "f",
    "double": "d",
    "long double": "d",
    "_Bool": "B",
    "bool": "B",
}

# Homogeneous C float unions from GLKit encoded as flat float-array structs for 32/64-bit ABI bridging.
FLOAT_ARRAY_UNIONS = {
    "_GLKVector2": 2,
    "_GLKVector3": 3,
    "_GLKVector4": 4,
    "_GLKQuaternion": 4,
    "_GLKMatrix2": 4,
    "_GLKMatrix3": 9,
    "_GLKMatrix4": 16,
}

# CoreGraphics/UIKit float typedefs whose 64-bit host representation widens to f64 (CGFloat).
CGFLOAT_TYPEDEFS = {"CGFloat", "CGPDFReal", "UIWindowLevel", "MKZoomScale"}


@dataclass
class FieldInfo:
    """One field inside a C struct or union parsed from the Clang AST."""

    name: str | None
    qualified_type: str
    desugared_type: str
    is_bitfield: bool = False
    bitfield_width: int = 0
    nested_record_id: str | None = None


@dataclass
class RecordInfo:
    """A complete C struct or union definition from the Clang AST."""

    node_id: str
    tag_kind: str
    name: str
    fields: list[FieldInfo] = field(default_factory=list)


@dataclass
class SdkIndex:
    """Parsed Clang AST and lookup tables for the local iOS 6.1 SDK."""

    sdk_path: Path
    root: dict
    nodes_by_id: dict[str, dict] = field(default_factory=dict)
    typedefs: dict[str, tuple[str, str]] = field(default_factory=dict)
    typedef_records: dict[str, str] = field(default_factory=dict)
    records_by_id: dict[str, RecordInfo] = field(default_factory=dict)
    records_by_tag: dict[tuple[str, str], RecordInfo] = field(default_factory=dict)
    enum_underlying: dict[str, str] = field(default_factory=dict)
    enum_underlying_qualified: dict[str, str] = field(default_factory=dict)
    objc_classes: dict[str, str | None] = field(default_factory=dict)
    objc_protocols: set[str] = field(default_factory=set)

    def class_depth(self, class_name: str) -> int:
        """Returns the inheritance depth of `class_name` (0 for root classes)."""
        depth = 0
        current = class_name
        visited: set[str] = set()
        while current in self.objc_classes and current not in visited:
            visited.add(current)
            parent = self.objc_classes[current]
            if not parent:
                break
            depth += 1
            current = parent
        return depth

    def is_cgfloat_type(self, qualified_type: str) -> bool:
        """Reports whether `qualified_type` resolves through a `CGFloat` typedef chain."""
        current = clean_type(qualified_type)
        visited: set[str] = set()
        while current and current not in visited:
            visited.add(current)
            if current in CGFLOAT_TYPEDEFS:
                return True
            if current not in self.typedefs:
                return False
            next_qualified, _ = self.typedefs[current]
            current = clean_type(next_qualified)
        return False

    def is_real_float(self, type_info: dict) -> bool:
        """Reports whether a scalar or pointer parameter uses C `float` (not `CGFloat`)."""
        qualified_type = clean_type(type_info.get("qualType", ""))
        desugared = clean_type(type_info.get("desugaredQualType", qualified_type))
        if desugared.endswith("*"):
            pointee_desugared = strip_trailing_pointer(desugared)
            if pointee_desugared != "float":
                return False
            pointee_qualified = (
                strip_trailing_pointer(qualified_type) if qualified_type.endswith("*") else pointee_desugared
            )
            return not self.is_cgfloat_type(pointee_qualified)
        if desugared != "float":
            return False
        return not self.is_cgfloat_type(qualified_type)

    def is_va_list_type(self, type_info: dict) -> bool:
        """Reports whether `type_info` is Apple's `va_list` typedef."""
        qualified_type = clean_type(type_info.get("qualType", ""))
        return qualified_type in ("va_list", "__builtin_va_list", "std::va_list")

    def resolve_record(self, qualified_type: str, desugared: str) -> tuple[RecordInfo | None, str]:
        """Finds the complete `RecordInfo` and Objective-C tag name for a struct or union type."""
        cleaned_qualified = clean_type(qualified_type)
        cleaned_desugared = clean_type(desugared)
        # Try explicit typedef-owned record first so anonymous typedef structs resolve cleanly.
        if cleaned_qualified in self.typedef_records:
            record = self.records_by_id.get(self.typedef_records[cleaned_qualified])
            if record is not None:
                tag_name = record.name or cleaned_qualified
                return record, tag_name
        match = re.match(r"^(struct|union)\s+([A-Za-z0-9_]+)$", cleaned_desugared)
        if match:
            tag_kind, tag_name = match.group(1), match.group(2)
            record = self.records_by_tag.get((tag_kind, tag_name))
            if record is not None:
                return record, tag_name
            if tag_name in self.typedef_records:
                record = self.records_by_id.get(self.typedef_records[tag_name])
                if record is not None:
                    return record, record.name or tag_name
            return None, tag_name
        return None, "?"

    def encode_objc_type(self, type_info: dict, depth: int = 0) -> str:
        """Converts one Clang AST type dictionary into an armv7 Objective-C type encoding."""
        qualified_type = type_info.get("qualType", "")
        desugared = type_info.get("desugaredQualType", qualified_type)
        return self.encode_type_strings(qualified_type, desugared, depth)

    def encode_type_strings(self, qualified_type: str, desugared: str, depth: int = 0) -> str:
        """Converts `(qualified_type, desugared)` C/ObjC strings into an armv7 type encoding."""
        if depth > 6:
            return "^v"
        raw_qualified = strip_objc_protocols(clean_type(qualified_type))
        raw_desugared = strip_objc_protocols(clean_type(desugared))

        if raw_qualified in ("id", "instancetype") or raw_desugared == "id":
            return "@"
        if raw_qualified == "Class" or raw_desugared == "Class":
            return "#"
        if raw_qualified == "SEL" or raw_desugared == "SEL":
            return ":"
        if raw_qualified == "BOOL":
            return "c"
        if "(^)" in raw_qualified or "(^)" in raw_desugared or "(^" in raw_desugared:
            return "@?"

        # Function pointer.
        if "(*)" in raw_desugared or "(*" in raw_desugared:
            return "^?"

        # Fixed-size C array.
        array_match = ARRAY_SUFFIX_PATTERN.match(raw_desugared)
        if array_match:
            element_string = array_match.group(1).strip()
            count = array_match.group(2)
            element_code = self.encode_type_strings(element_string, element_string, depth + 1)
            return f"[{count}{element_code}]"

        # Objective-C object pointers (`NSString *`, `UIView *`, `id<Proto>`).
        if self._is_objc_object_pointer(raw_qualified) or self._is_objc_object_pointer(raw_desugared):
            return "@"

        # C strings (`char *` / `const char *`).
        if raw_desugared in ("char *", "signed char *"):
            return "*"

        # Other pointer types.
        if raw_desugared.endswith("*"):
            pointee_desugared = strip_trailing_pointer(raw_desugared)
            if raw_qualified.endswith("*"):
                pointee_qualified = strip_trailing_pointer(raw_qualified)
            else:
                # Pointer typedef (e.g. NSRangePointer -> NSRange *): avoid re-expanding the pointer.
                pointee_qualified = pointee_desugared
            if pointee_qualified in ("id", "instancetype") or pointee_desugared == "id":
                return "^@"
            if self._is_objc_object_pointer(pointee_qualified) or self._is_objc_object_pointer(pointee_desugared):
                return "^@"
            if pointee_desugared == "void":
                return "^v"
            # Resolve typedefs on the pointee so NSRangePointer encodes as ^{_NSRange=II}.
            resolved_pointee = pointee_desugared
            visited_pointee: set[str] = set()
            while resolved_pointee in self.typedefs and resolved_pointee not in visited_pointee:
                visited_pointee.add(resolved_pointee)
                _, next_desugared = self.typedefs[resolved_pointee]
                resolved_pointee = strip_objc_protocols(clean_type(next_desugared))
            # Avoid infinite recursion or huge encodings inside pointer-to-struct pointees.
            inner_match = re.match(r"^(struct|union)\s+([A-Za-z0-9_]+)$", resolved_pointee)
            if inner_match:
                tag_kind, tag_name = inner_match.group(1), inner_match.group(2)
                # Keep full fields for structs the bridge converts through out-parameters.
                if tag_name in (
                    "CGPoint",
                    "CGSize",
                    "CGRect",
                    "CGAffineTransform",
                    "CATransform3D",
                    "UIEdgeInsets",
                    "UIOffset",
                    "_NSRange",
                    "NSFastEnumerationState",
                    "NSDecimal",
                    "CMTime",
                    "CMTimeRange",
                    "CFRange",
                ):
                    encoded_record = self.encode_type_strings(pointee_qualified, resolved_pointee, depth + 1)
                    return f"^{encoded_record}"
                opener, closer = ("{", "}") if tag_kind == "struct" else ("(", ")")
                return f"^{opener}{tag_name}={closer}"
            inner_code = self.encode_type_strings(pointee_qualified, resolved_pointee, depth + 1)
            return f"^{inner_code}"

        if raw_desugared in SCALAR_ENCODINGS:
            return SCALAR_ENCODINGS[raw_desugared]

        if raw_desugared.startswith("enum "):
            enum_name = raw_desugared[len("enum ") :].strip()
            underlying = self.enum_underlying.get(enum_name) or self.enum_underlying.get(raw_qualified)
            if underlying and underlying in SCALAR_ENCODINGS:
                return SCALAR_ENCODINGS[underlying]
            if raw_qualified in self.typedefs:
                _, typed_desugared = self.typedefs[raw_qualified]
                cleaned_typed = clean_type(typed_desugared)
                if cleaned_typed in SCALAR_ENCODINGS:
                    return SCALAR_ENCODINGS[cleaned_typed]
            return "i"

        if raw_desugared.startswith(("struct ", "union ")):
            return self._encode_record(raw_qualified, raw_desugared, depth)

        if raw_desugared in self.typedefs:
            next_qualified, next_desugared = self.typedefs[raw_desugared]
            if clean_type(next_qualified) != raw_desugared or clean_type(next_desugared) != raw_desugared:
                return self.encode_type_strings(next_qualified, next_desugared, depth + 1)

        if raw_qualified in self.typedefs:
            next_qualified, next_desugared = self.typedefs[raw_qualified]
            if clean_type(next_qualified) != raw_qualified or clean_type(next_desugared) != raw_desugared:
                return self.encode_type_strings(next_qualified, next_desugared, depth + 1)

        raise ValueError(f"cannot encode type qualified={qualified_type!r} desugared={desugared!r}")

    def _is_objc_object_pointer(self, type_name: str) -> bool:
        """Reports whether `type_name` is an Objective-C object pointer (`NSFoo *`)."""
        if not type_name.endswith("*"):
            return False
        base = type_name[:-1].strip()
        if base.endswith("*"):
            return False
        return base in self.objc_classes or base == "Protocol"

    def _encode_record(self, raw_qualified: str, raw_desugared: str, depth: int) -> str:
        """Encodes a struct or union by value as `{Name=fields}` or `(Name=fields)`."""
        record, tag_name = self.resolve_record(raw_qualified, raw_desugared)
        if tag_name in FLOAT_ARRAY_UNIONS:
            return f"{{{tag_name}=[{FLOAT_ARRAY_UNIONS[tag_name]}f]}}"
        if record is None:
            tag_kind = "union" if raw_desugared.startswith("union ") else "struct"
            opener, closer = ("{", "}") if tag_kind == "struct" else ("(", ")")
            return f"{opener}{tag_name}={closer}"
        return self._encode_record_info(record, tag_name, depth)

    def _encode_record_info(self, record: RecordInfo, tag_name: str, depth: int) -> str:
        """Encodes a resolved `RecordInfo` into Objective-C struct/union syntax."""
        if tag_name in FLOAT_ARRAY_UNIONS:
            return f"{{{tag_name}=[{FLOAT_ARRAY_UNIONS[tag_name]}f]}}"
        opener, closer = ("{", "}") if record.tag_kind == "struct" else ("(", ")")
        if depth > 4:
            return f"{opener}{tag_name}={closer}"
        if record.tag_kind == "union":
            encoded_members = []
            for item in record.fields:
                encoded_members.append(self._encode_field(item, depth + 1))
            return f"({tag_name}={''.join(encoded_members)})"

        parts: list[str] = []
        pending_bits = 0
        for item in record.fields:
            if item.is_bitfield:
                width = item.bitfield_width or 1
                pending_bits += width
                if pending_bits >= 32:
                    parts.append("I")
                    pending_bits = 0
                continue
            if pending_bits > 0:
                parts.append("I" if pending_bits > 16 else ("S" if pending_bits > 8 else "C"))
                pending_bits = 0
            parts.append(self._encode_field(item, depth + 1))
        if pending_bits > 0:
            parts.append("I" if pending_bits > 16 else ("S" if pending_bits > 8 else "C"))
        return f"{{{tag_name}={''.join(parts)}}}"

    def _encode_field(self, item: FieldInfo, depth: int) -> str:
        """Encodes one struct or union field, including nested anonymous records."""
        if item.nested_record_id and item.nested_record_id in self.records_by_id:
            nested = self.records_by_id[item.nested_record_id]
            nested_name = nested.name or "?"
            return self._encode_record_info(nested, nested_name, depth)
        return self.encode_type_strings(item.qualified_type, item.desugared_type, depth)


def load_sdk_index(sdk_path: Path = DEFAULT_SDK_PATH, extra_imports: list[str] | None = None) -> SdkIndex:
    """Parses all public iOS 6.1 framework headers via Clang and returns a populated `SdkIndex`."""
    frameworks_folder = sdk_path / "System/Library/Frameworks"
    if not frameworks_folder.is_dir():
        raise FileNotFoundError(f"iOS 6.1 SDK frameworks folder not found at {frameworks_folder}")

    imports: list[str] = []
    for entry in sorted(os.listdir(frameworks_folder)):
        if not entry.endswith(".framework"):
            continue
        framework = entry[: -len(".framework")]
        if framework in SKIPPED_FRAMEWORKS:
            continue
        headers_folder = frameworks_folder / entry / "Headers"
        if not headers_folder.is_dir():
            continue
        umbrella = headers_folder / f"{framework}.h"
        if umbrella.is_file():
            imports.append(f"#import <{framework}/{framework}.h>")
        else:
            for header in sorted(os.listdir(headers_folder)):
                if header.endswith(".h"):
                    imports.append(f"#import <{framework}/{header}>")

    imports.extend(EXTRA_IMPORTS)
    if extra_imports:
        imports.extend(extra_imports)

    command = [
        "clang",
        "-target",
        "i386-apple-ios6.1-simulator",
        "-isysroot",
        str(sdk_path),
        "-F",
        str(frameworks_folder),
        "-x",
        "objective-c",
        "-Xclang",
        "-ast-dump=json",
        "-fsyntax-only",
        "-Wno-everything",
        "-",
    ]
    completed = subprocess.run(
        command,
        input="\n".join(imports) + "\n",
        text=True,
        capture_output=True,
        check=True,
    )
    root = json.loads(completed.stdout)
    index = SdkIndex(sdk_path=sdk_path, root=root)
    _populate_index(index)
    return index


def clean_type(text: str) -> str:
    """Strips C/Objective-C type qualifiers and normalizes whitespace."""
    without_qualifiers = QUALIFIER_PATTERN.sub(" ", text)
    normalized = " ".join(without_qualifiers.split())
    normalized = normalized.replace(" *", "*").replace("*", " *")
    normalized = normalized.replace("( *", "(*").replace("( ^", "(^")
    return " ".join(normalized.split()).strip()


def strip_objc_protocols(text: str) -> str:
    """Removes Objective-C protocol qualifiers such as `<NSCopying>` from a type string."""
    previous = None
    current = text
    while current != previous:
        previous = current
        current = OBJECT_PROTOCOL_PATTERN.sub("", current)
    return " ".join(current.split()).strip()


def strip_trailing_pointer(text: str) -> str:
    """Removes one trailing pointer `*` from a normalized type string."""
    if text.endswith("*"):
        return text[:-1].strip()
    return text


def _populate_index(index: SdkIndex) -> None:
    """Walks top-level AST declarations to populate classes, typedefs, enums, and records."""
    for node in index.root.get("inner", []):
        node_id = node.get("id")
        if node_id:
            index.nodes_by_id[node_id] = node
        kind = node.get("kind")
        if kind == "ObjCInterfaceDecl":
            name = node.get("name")
            if name:
                superclass = node.get("super", {}).get("name")
                if superclass or name not in index.objc_classes:
                    index.objc_classes[name] = superclass
        elif kind == "ObjCProtocolDecl":
            name = node.get("name")
            if name:
                index.objc_protocols.add(name)
        elif kind == "EnumDecl":
            name = node.get("name")
            fixed = node.get("fixedUnderlyingType")
            if name and fixed:
                underlying = clean_type(fixed.get("desugaredQualType", fixed.get("qualType", "")))
                qualified_underlying = clean_type(fixed.get("qualType", ""))
                if underlying:
                    index.enum_underlying[name] = underlying
                if qualified_underlying:
                    index.enum_underlying_qualified[name] = qualified_underlying
        elif kind == "RecordDecl" and node.get("completeDefinition"):
            _register_record(index, node)
        elif kind == "TypedefDecl":
            name = node.get("name")
            type_info = node.get("type", {})
            if name:
                qualified_type = type_info.get("qualType", "")
                desugared = type_info.get("desugaredQualType", qualified_type)
                index.typedefs[name] = (qualified_type, desugared)
                record_id = _find_owned_record_id(node)
                if record_id:
                    index.typedef_records[name] = record_id


def _register_record(index: SdkIndex, node: dict) -> RecordInfo:
    """Registers a complete `RecordDecl` and any nested anonymous records inside it."""
    tag_kind = node.get("tagUsed", "struct")
    name = node.get("name") or ""
    node_id = node.get("id", "")
    nested_by_qualified: dict[str, str] = {}
    fields: list[FieldInfo] = []

    for child in node.get("inner", []):
        child_kind = child.get("kind")
        if child_kind == "RecordDecl" and child.get("completeDefinition"):
            nested = _register_record(index, child)
            # Clang labels anonymous nested records by source location in FieldDecl.qualType.
            nested_by_qualified[nested.node_id] = nested.node_id
            for location_key in _anonymous_record_keys(child):
                nested_by_qualified[location_key] = nested.node_id
        elif child_kind == "FieldDecl":
            field_type = child.get("type", {})
            qualified_type = field_type.get("qualType", "")
            desugared = field_type.get("desugaredQualType", qualified_type)
            is_bitfield = bool(child.get("isBitfield"))
            bit_width = _extract_bitfield_width(child) if is_bitfield else 0
            nested_id = _match_nested_record(qualified_type, desugared, nested_by_qualified)
            fields.append(
                FieldInfo(
                    name=child.get("name"),
                    qualified_type=qualified_type,
                    desugared_type=desugared,
                    is_bitfield=is_bitfield,
                    bitfield_width=bit_width,
                    nested_record_id=nested_id,
                )
            )

    record = RecordInfo(node_id=node_id, tag_kind=tag_kind, name=name, fields=fields)
    if node_id:
        index.records_by_id[node_id] = record
    if name:
        index.records_by_tag[(tag_kind, name)] = record
    return record


def _anonymous_record_keys(node: dict) -> list[str]:
    """Builds substring keys matching Clang's `(anonymous at file:line:col)` field names."""
    location = node.get("loc", {})
    line = location.get("line")
    column = location.get("col")
    if line is not None and column is not None:
        return [f":{line}:{column})"]
    return []


def _match_nested_record(qualified_type: str, desugared: str, nested_by_qualified: dict[str, str]) -> str | None:
    """Matches an anonymous nested field type back to its `RecordDecl` node ID."""
    for candidate in (qualified_type, desugared):
        if "(anonymous at " not in candidate:
            continue
        for suffix, record_id in nested_by_qualified.items():
            if suffix.startswith(":") and candidate.endswith(suffix):
                return record_id
    return None


def _extract_bitfield_width(field_node: dict) -> int:
    """Reads the constant integer bit width from a `FieldDecl` bitfield child node."""
    for child in field_node.get("inner", []):
        if child.get("kind") == "IntegerLiteral" and "value" in child:
            return int(child["value"])
        if child.get("kind") == "ConstantExpr" and "value" in child:
            return int(child["value"])
    return 1


def _find_owned_record_id(typedef_node: dict) -> str | None:
    """Finds the `RecordDecl` ID owned or referenced directly by a `TypedefDecl`."""
    stack = list(typedef_node.get("inner", []))
    while stack:
        current = stack.pop()
        if not isinstance(current, dict):
            continue
        if current.get("kind") == "RecordType" and "decl" in current:
            return current["decl"].get("id")
        if current.get("kind") in ("ElaboratedType", "TypedefType"):
            stack.extend(current.get("inner", []))
    return None
