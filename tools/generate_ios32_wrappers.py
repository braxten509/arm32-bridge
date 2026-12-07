#!/usr/bin/env python3
"""Generates `ios/src/iphone_32bit/apple/generated.rs` from Apple's local iOS 6.1 SDK headers.

Run by developers after adding new argument converters or updating the SDK index. Uses
`tools/ios32_headers.py` (Clang JSON AST over all 49 iOS 6.1 frameworks plus CommonCrypto) to
emit 32-bit C function wrappers and data-constant adapters that register automatically whenever
the 64-bit host symbol table provides the matching symbol.

Main parts, in order: path/classification tables (handle types, object types, skipped hand-written
symbols), AST header filtering, C type-to-marker conversion, and Rust code emission.

Usage: `python3 tools/generate_ios32_wrappers.py [sdk_path] [output.rs]`
"""

from __future__ import annotations

import os
import re
import sys
from pathlib import Path

import ios32_headers
from ios32_wrapper_tables import (
    ARRAY_PARAMETER_HINTS,
    BY_VALUE_STRUCTS,
    BYTES_CONSTANTS,
    CF_OBJECT_COLLECTION_PREFIXES,
    EXTRA_OBJECT_CONSTANTS,
    GEOMETRY_CONSTANTS,
    HANDLE_RETURN_OVERRIDES,
    HANDLE_TYPEDEFS,
    IDENTICAL_LAYOUT_STRUCTS,
    OBJECT_REF_PREFIXES,
    OUT_STRUCT_POINTERS,
    SKIPPED_FRAMEWORK_FOLDERS,
    SKIPPED_FUNCTIONS,
)

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUTPUT_PATH = REPO_ROOT / "ios/src/iphone_32bit/apple/generated.rs"
HANDWRITTEN_ROOT = REPO_ROOT / "ios/src/iphone_32bit"
# Constants declared `float` in iOS 6.1 headers that widened to `CGFloat` (`f64`) on 64-bit iOS 7+.
CGFLOAT_SCALAR_CONSTANTS = {
    "UIScrollViewDecelerationRateFast",
    "UIScrollViewDecelerationRateNormal",
}


def collect_handwritten_symbols() -> tuple[set[str], set[str]]:
    """Scans `ios/src/iphone_32bit/` (excluding `generated.rs` and tests) for registered symbols."""
    functions: set[str] = set(SKIPPED_FUNCTIONS)
    data_symbols: set[str] = set()

    for root_folder, _, filenames in os.walk(HANDWRITTEN_ROOT):
        for filename in sorted(filenames):
            if not filename.endswith(".rs") or filename == "generated.rs" or "_tests.rs" in filename:
                continue
            if filename == "test_support.rs":
                continue
            path = Path(root_folder) / filename
            text = path.read_text()
            for match in re.finditer(r'"([A-Za-z_][A-Za-z0-9_$]*)"\s*=>\s*fn\(', text):
                functions.add(match.group(1))
            for match in re.finditer(r'(?:function|register_function|without_lock!)\(\s*"([^"]+)"', text):
                functions.add(match.group(1))
            for match in re.finditer(
                r'(?:data|data_words|data_bytes|data_pointer_to_cstring|object_constant|struct_constant(?:::<[^>]+>)?|float_constant|double_constant|u64_constant|u32_constant|word_constant|bytes_constant)\(\s*"([^"]+)"',
                text,
            ):
                data_symbols.add(match.group(1))
            for match in re.finditer(
                r"const\s+(?:WORD_CONSTANTS|WINDOW_LEVEL_CONSTANTS|OBJECT_CONSTANTS|PROPERTY_CONSTANTS|REUSED|RENAMED)[^=]*=\s*&\[(.*?)\];",
                text,
                re.S,
            ):
                for item in re.findall(r'"([A-Za-z_][A-Za-z0-9_$]*)"', match.group(1)):
                    if "CONSTANT" in match.group(0):
                        data_symbols.add(item)
                    else:
                        functions.add(item)
            for match in re.finditer(r"for\s+name\s+in\s+\[(.*?)\]", text, re.S):
                target = data_symbols if "constant" in text[match.end() : match.end() + 120] else functions
                for item in re.findall(r'"([A-Za-z_][A-Za-z0-9_$]*)"', match.group(1)):
                    target.add(item)
            # Also collect string literals from HOST_FUNCTIONS in objects/functions/mod.rs.
            if filename == "mod.rs" and "objects/functions" in str(path):
                for match in re.finditer(r'\(\s*"([A-Za-z_][A-Za-z0-9_$]*)"\s*,', text):
                    functions.add(match.group(1))

    # Core Animation string constants are registered dynamically via animation::CONSTANT_NAMES.
    animation_constants = REPO_ROOT / "ios/src/apple/graphics/animation/constants.rs"
    if animation_constants.is_file():
        block = re.search(r"pub\s+const\s+CONSTANT_NAMES[^=]*=\s*&\[(.*?)\];", animation_constants.read_text(), re.S)
        if block:
            for match in re.finditer(r'"(kCA[A-Za-z0-9_]+)"', block.group(1)):
                data_symbols.add(match.group(1))

    return functions, data_symbols


def declaration_file(node: dict, current_file: str) -> str:
    """Tracks the current header file across Clang's incremental AST `loc.file` updates."""
    location = node.get("loc", {})
    if isinstance(location, dict):
        if "file" in location:
            return location["file"]
        expansion = location.get("expansionLoc")
        if isinstance(expansion, dict) and "file" in expansion:
            return expansion["file"]
        spelling = location.get("spellingLoc")
        if isinstance(spelling, dict) and "file" in spelling:
            return spelling["file"]
    return current_file


def is_apple_framework_header(path: str) -> bool:
    """Reports whether `path` is an iOS framework or CommonCrypto header we generate wrappers for."""
    if not path:
        return False
    if any(skipped in path for skipped in SKIPPED_FRAMEWORK_FOLDERS):
        return False
    return "/System/Library/Frameworks/" in path or "/usr/include/CommonCrypto/" in path


def classify_function(
    index: ios32_headers.SdkIndex,
    node: dict,
) -> tuple[list[tuple[str, str]], str | None] | None:
    """Maps a `FunctionDecl` AST node to `([(param_name, marker), ...], return_marker)` or `None`."""
    name = node.get("name", "")
    if not name or node.get("variadic") or node.get("storageClass") not in (None, "extern"):
        return None
    inner = node.get("inner", [])
    if any(child.get("kind") == "CompoundStmt" for child in inner):
        return None
    if any(child.get("kind") in ("FormatAttr", "SentinelAttr") for child in inner):
        return None

    full_type = node.get("type", {})
    return_qualified = _extract_function_return_type(full_type.get("qualType", ""))
    return_desugared = _extract_function_return_type(full_type.get("desugaredQualType", full_type.get("qualType", "")))
    if not return_qualified:
        return None

    if name in HANDLE_RETURN_OVERRIDES:
        return_marker: str | None = HANDLE_RETURN_OVERRIDES[name]
    else:
        return_marker = _map_return_type(index, name, return_qualified, return_desugared)
        if return_marker == "UNSUPPORTED":
            return None

    parameters = [child for child in inner if child.get("kind") == "ParmVarDecl"]
    has_count_argument = any(
        any(word in (item.get("name") or "").lower() for word in ("count", "num", "size", "length", "capacity"))
        for item in parameters
    )
    mapped_parameters: list[tuple[str, str]] = []
    for position, parameter in enumerate(parameters):
        parameter_name = parameter.get("name") or f"argument_{position}"
        parameter_type = parameter.get("type", {})
        marker = _map_parameter_type(index, name, parameter_name, parameter_type, has_count_argument)
        if marker is None:
            return None
        mapped_parameters.append((f"p{position}", marker))

    return mapped_parameters, return_marker


def _resolve_type(index: ios32_headers.SdkIndex, type_name: str) -> tuple[str, str]:
    """Walks typedef chains returning `(semantic_name, final_desugared)`."""
    current = ios32_headers.strip_objc_protocols(ios32_headers.clean_type(type_name))
    semantic = current
    visited: set[str] = set()
    while current in index.typedefs and current not in visited:
        visited.add(current)
        if _is_semantic_typedef(current):
            semantic = current
        next_qualified, next_desugared = index.typedefs[current]
        cleaned_qualified = ios32_headers.strip_objc_protocols(ios32_headers.clean_type(next_qualified))
        cleaned_desugared = ios32_headers.strip_objc_protocols(ios32_headers.clean_type(next_desugared))
        if _is_semantic_typedef(cleaned_qualified) and not _is_semantic_typedef(semantic):
            semantic = cleaned_qualified
        current = cleaned_desugared if cleaned_desugared != current else cleaned_qualified
    return semantic, current


def _is_semantic_typedef(name: str) -> bool:
    """Reports whether typedef `name` carries 32-bit vs 64-bit ABI meaning we must preserve."""
    return (
        name in HANDLE_TYPEDEFS
        or name in BY_VALUE_STRUCTS
        or name in OUT_STRUCT_POINTERS
        or name in ios32_headers.CGFLOAT_TYPEDEFS
        or name
        in (
            "NSInteger",
            "NSUInteger",
            "CFIndex",
            "CFOptionFlags",
            "CFTypeID",
            "CFHashCode",
            "CMItemCount",
            "CMItemIndex",
            "size_t",
            "ssize_t",
            "ptrdiff_t",
            "intptr_t",
            "uintptr_t",
            "BOOL",
            "Boolean",
            "SEL",
            "id",
            "Class",
        )
        or (name.endswith("Ref") and name.startswith(OBJECT_REF_PREFIXES))
    )


def classify_data_constant(index: ios32_headers.SdkIndex, node: dict) -> tuple[str, str] | None:
    """Maps an `extern` `VarDecl` AST node to `(helper_kind, extra_argument)` or `None`."""
    if node.get("storageClass") != "extern":
        return None
    type_info = node.get("type", {})
    qualified_type = ios32_headers.strip_objc_protocols(ios32_headers.clean_type(type_info.get("qualType", "")))
    desugared = ios32_headers.strip_objc_protocols(
        ios32_headers.clean_type(type_info.get("desugaredQualType", qualified_type))
    )

    if qualified_type in GEOMETRY_CONSTANTS:
        return ("struct", GEOMETRY_CONSTANTS[qualified_type])
    if qualified_type in BYTES_CONSTANTS:
        size, align = BYTES_CONSTANTS[qualified_type]
        return ("bytes", f"{size}, {align}")
    if qualified_type == "CFAllocatorRef":
        return ("word", "")
    if qualified_type in HANDLE_TYPEDEFS:
        return ("word", "")
    if _is_object_ref_name(index, qualified_type, desugared):
        return ("object", "")
    if index.is_cgfloat_type(qualified_type) or node.get("name", "") in CGFLOAT_SCALAR_CONSTANTS:
        return ("float", "")
    if desugared == "double":
        return ("double", "")
    if desugared in ("unsigned long long", "long long"):
        return ("u64", "")
    if qualified_type in ("NSUInteger", "NSInteger", "CFIndex", "CFOptionFlags", "CFTypeID", "size_t"):
        return ("word", "")
    if desugared in ("unsigned int", "int", "unsigned long", "long", "float"):
        return ("u32", "")
    return None


def _extract_function_return_type(signature_text: str) -> str:
    """Extracts the return type prefix before the first top-level `(` in a Clang function qualType."""
    depth = 0
    for offset, character in enumerate(signature_text):
        if character == "(":
            if depth == 0:
                return signature_text[:offset].strip()
            depth += 1
        elif character == ")":
            depth -= 1
    return ""


def _is_object_ref_name(index: ios32_headers.SdkIndex, qualified_type: str, desugared: str) -> bool:
    """Reports whether a normalized type is a bridged Apple object pointer (CF/CG/CV/CM/ObjC)."""
    if qualified_type in HANDLE_TYPEDEFS:
        return False
    if qualified_type in ("id", "Class"):
        return True
    if qualified_type.endswith("*") and not qualified_type.endswith("**"):
        base = qualified_type[:-1].strip()
        if base in index.objc_classes or base == "Protocol":
            return True
    if qualified_type.endswith("Ref") and qualified_type.startswith(OBJECT_REF_PREFIXES):
        return True
    if desugared.endswith("*"):
        base = desugared[:-1].strip()
        if base in index.objc_classes:
            return True
    return False


def _resolve_scalar_marker(index: ios32_headers.SdkIndex, qualified_type: str, desugared: str) -> str | None:
    """Maps scalar and enum C types to their 32-bit `Param`/`Return` marker name."""
    semantic, final_type = _resolve_type(index, qualified_type)
    if desugared and final_type == semantic:
        _, final_type = _resolve_type(index, desugared)

    if semantic in ("NSInteger", "CFIndex", "CMItemCount", "CMItemIndex", "ptrdiff_t", "ssize_t", "intptr_t"):
        return "Long"
    if semantic in ("NSUInteger", "CFOptionFlags", "CFTypeID", "CFHashCode", "size_t", "uintptr_t"):
        return "Word"
    if semantic in ("BOOL", "Boolean", "bool", "_Bool") or final_type in ("bool", "_Bool"):
        return "Bool"
    if index.is_cgfloat_type(semantic) or index.is_cgfloat_type(qualified_type):
        return "Float"

    if final_type.startswith("enum "):
        enum_name = final_type[len("enum ") :].strip()
        qualified_underlying = index.enum_underlying_qualified.get(enum_name) or index.enum_underlying_qualified.get(
            semantic
        )
        if qualified_underlying:
            qualified_semantic, _ = _resolve_type(index, qualified_underlying)
            if qualified_semantic in ("NSInteger", "CFIndex"):
                return "Long"
            if qualified_semantic in ("NSUInteger", "CFOptionFlags"):
                return "Word"
        underlying = index.enum_underlying.get(enum_name) or index.enum_underlying.get(semantic)
        if underlying:
            underlying_semantic, underlying_final = _resolve_type(index, underlying)
            if underlying_semantic in ("NSInteger", "CFIndex"):
                return "Long"
            if underlying_semantic in ("NSUInteger", "CFOptionFlags"):
                return "Word"
            if underlying_final in ("unsigned int", "unsigned long"):
                return "U32"
            if underlying_final in ("int", "long"):
                return "I32"
            if underlying_final == "unsigned long long":
                return "U64"
            if underlying_final == "long long":
                return "I64"
        return "I32"

    mapping = {
        "signed char": "I8",
        "char": "I8",
        "unsigned char": "Byte",
        "short": "I16",
        "signed short": "I16",
        "unsigned short": "U16",
        "int": "I32",
        "signed": "I32",
        "signed int": "I32",
        "unsigned": "U32",
        "unsigned int": "U32",
        "long": "I32",
        "signed long": "I32",
        "unsigned long": "U32",
        "long long": "I64",
        "signed long long": "I64",
        "unsigned long long": "U64",
        "float": "F32",
        "double": "F64",
    }
    return mapping.get(final_type)


def _map_return_type(
    index: ios32_headers.SdkIndex,
    function_name: str,
    raw_qualified: str,
    raw_desugared: str,
) -> str | None:
    """Maps a C function return type to a marker (`None` for void, `'UNSUPPORTED'` if unbridgeable)."""
    qualified_type, desugared = _resolve_type(index, raw_qualified)
    if raw_desugared and raw_desugared != raw_qualified:
        _, desugared = _resolve_type(index, raw_desugared)

    if qualified_type == "void" or desugared == "void":
        return None
    if "(^" in desugared or "(*" in desugared:
        return "UNSUPPORTED"
    if qualified_type in BY_VALUE_STRUCTS:
        return BY_VALUE_STRUCTS[qualified_type]
    if qualified_type in HANDLE_TYPEDEFS:
        return "Handle"
    if _is_object_ref_name(index, qualified_type, desugared):
        return "Obj"
    if qualified_type == "SEL":
        return "UNSUPPORTED"
    if desugared in ("char *", "signed char *"):
        return "CStr"
    if desugared == "void *" and function_name.startswith(CF_OBJECT_COLLECTION_PREFIXES):
        return "Obj"
    if desugared in ("void *", "unsigned char *"):
        return "Ptr"
    scalar = _resolve_scalar_marker(index, qualified_type, desugared)
    if scalar is not None:
        return scalar
    return "UNSUPPORTED"


def _map_parameter_type(
    index: ios32_headers.SdkIndex,
    function_name: str,
    parameter_name: str,
    type_info: dict,
    has_count_argument: bool,
) -> str | None:
    """Maps one C function parameter to a 32-bit `Param` marker, or `None` if unsupported."""
    raw_qualified = type_info.get("qualType", "")
    raw_desugared = type_info.get("desugaredQualType", raw_qualified)
    is_const_pointee = "const " in raw_qualified.split("*")[0] if "*" in raw_qualified else False
    qualified_type = ios32_headers.strip_objc_protocols(ios32_headers.clean_type(raw_qualified))
    desugared = ios32_headers.strip_objc_protocols(ios32_headers.clean_type(raw_desugared))

    if "(^" in desugared or "(*" in desugared or "[" in desugared:
        return None
    if qualified_type == "SEL":
        return "Sel"
    if qualified_type in BY_VALUE_STRUCTS:
        return BY_VALUE_STRUCTS[qualified_type]
    if qualified_type in HANDLE_TYPEDEFS:
        return "Handle"
    if _is_object_ref_name(index, qualified_type, desugared):
        return "Obj"

    if desugared.endswith("*"):
        return _map_pointer_parameter(
            index,
            function_name,
            parameter_name,
            qualified_type,
            desugared,
            is_const_pointee,
            has_count_argument,
        )

    return _resolve_scalar_marker(index, qualified_type, desugared)


def _map_pointer_parameter(
    index: ios32_headers.SdkIndex,
    function_name: str,
    parameter_name: str,
    qualified_type: str,
    desugared: str,
    is_const_pointee: bool,
    has_count_argument: bool,
) -> str | None:
    """Maps a pointer parameter to `Ptr`, `AffinePtr`, or an out-parameter marker."""
    pointee_desugared = ios32_headers.strip_trailing_pointer(desugared)
    pointee_qualified = (
        ios32_headers.strip_trailing_pointer(qualified_type) if qualified_type.endswith("*") else pointee_desugared
    )
    pointee_semantic, pointee_final = _resolve_type(index, pointee_qualified)
    if pointee_desugared != pointee_qualified:
        _, pointee_final = _resolve_type(index, pointee_desugared)
    lower_name = parameter_name.lower()
    looks_like_array = has_count_argument and any(hint in lower_name for hint in ARRAY_PARAMETER_HINTS)

    if pointee_semantic == "CGAffineTransform" and is_const_pointee and not looks_like_array:
        return "AffinePtr"
    if pointee_semantic in OUT_STRUCT_POINTERS and not is_const_pointee and not looks_like_array:
        return OUT_STRUCT_POINTERS[pointee_semantic]
    if pointee_semantic in HANDLE_TYPEDEFS and not is_const_pointee and not looks_like_array:
        return "HandleOut"
    if _is_object_ref_name(index, pointee_semantic, pointee_final) and not is_const_pointee and not looks_like_array:
        return "ObjOut"
    if pointee_semantic in (
        "NSInteger",
        "CFIndex",
        "CMItemCount",
        "CMItemIndex",
        "ptrdiff_t",
        "ssize_t",
        "intptr_t",
    ) or pointee_final in ("long", "signed long"):
        return None if (is_const_pointee or looks_like_array) else "LongOut"
    if (
        pointee_semantic in ("NSUInteger", "CFOptionFlags", "CFTypeID", "CFHashCode", "size_t", "uintptr_t")
        or pointee_final == "unsigned long"
    ):
        return None if (is_const_pointee or looks_like_array) else "WordOut"
    if index.is_cgfloat_type(pointee_semantic) and not is_const_pointee and not looks_like_array:
        return "FloatOut"

    # CoreFoundation container elements are bridged objects, not raw guest pointers.
    if pointee_final == "void" and function_name.startswith(CF_OBJECT_COLLECTION_PREFIXES):
        if is_const_pointee and not looks_like_array:
            return "Obj"
        return None

    # Raw byte/fixed-width scalar buffers and pointers to identical-layout C structs pass straight through.
    if pointee_final in (
        "void",
        "char",
        "signed char",
        "unsigned char",
        "short",
        "unsigned short",
        "int",
        "unsigned int",
        "long long",
        "unsigned long long",
        "float",
        "double",
        "bool",
        "_Bool",
    ):
        if index.is_cgfloat_type(pointee_semantic):
            return None
        return "Ptr"

    if pointee_final.startswith("enum "):
        enum_marker = _resolve_scalar_marker(index, pointee_semantic, pointee_final)
        if enum_marker == "Long":
            return None if (is_const_pointee or looks_like_array) else "LongOut"
        if enum_marker == "Word":
            return None if (is_const_pointee or looks_like_array) else "WordOut"
        return "Ptr"

    struct_match = re.match(r"^struct\s+([A-Za-z0-9_]+)$", pointee_final)
    if struct_match and (
        struct_match.group(1) in IDENTICAL_LAYOUT_STRUCTS or pointee_semantic in IDENTICAL_LAYOUT_STRUCTS
    ):
        return "Ptr"

    return None


def emit_rust(
    functions: list[tuple[str, list[tuple[str, str]], str | None]],
    constants: list[tuple[str, str, str]],
) -> str:
    """Emits `ios/src/iphone_32bit/apple/generated.rs`."""
    lines = [
        "// Generated by tools/generate_ios32_wrappers.py from Apple's local iOS 6.1 SDK headers. Do not edit.",
        "#![allow(clippy::all, dead_code, unused_imports)]",
        "",
        "use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, Transform3D};",
        "",
        "use super::{",
        "    bytes_constant, double_constant, float_constant, has_host_data, has_host_function, host_functions,",
        "    object_constant, struct_constant, u32_constant, u64_constant, word_constant, AffinePtr, Bool, Byte,",
        "    CStr, CfRange, Coord2D, EdgeInsets, Float, FloatOut, Handle, HandleOut, Long, LongOut, MapRect,",
        "    MediaTime, MediaTimeRange, Obj, ObjOut, Offset, PointOut, Ptr, PtrOut, RangeOut, RectOut, Sel,",
        "    SizeOut, StreamErrorOut, TransformOut, UuidBytes, VideoDimensions, Word, WordOut, F32, F64, I16,",
        "    I32, I64, I8, U16, U32, U64,",
        "};",
        "",
        "/// Registers generated 32-bit wrappers for every iOS 6.1 C function and constant present on the host.",
        "pub fn register() {",
        "    for (name, handler) in generated_functions() {",
        "        if has_host_function(name) {",
        "            super::super::function(name, handler);",
        "        }",
        "    }",
        "    register_constants();",
        "}",
        "",
        "fn generated_functions() -> Vec<(&'static str, arm32_bridge::engine::runtime::Handler)> {",
        "    host_functions! {",
    ]

    for name, parameters, return_marker in functions:
        parameter_list = ", ".join(f"{param_name}: {marker}" for param_name, marker in parameters)
        return_part = f" -> {return_marker}" if return_marker else ""
        lines.append(f'        "{name}" => fn({parameter_list}){return_part};')

    lines.extend(
        [
            "    }",
            "}",
            "",
            "fn register_constants() {",
        ]
    )

    by_kind: dict[str, list[tuple[str, str]]] = {}
    for name, kind, extra in constants:
        by_kind.setdefault(kind, []).append((name, extra))

    for kind, helper in [
        ("object", "object_constant"),
        ("word", "word_constant"),
        ("float", "float_constant"),
        ("double", "double_constant"),
        ("u64", "u64_constant"),
        ("u32", "u32_constant"),
    ]:
        entries = by_kind.get(kind, [])
        if not entries:
            continue
        lines.append("    for name in [")
        for name, _ in entries:
            lines.append(f'        "{name}",')
        lines.extend(
            [
                "    ] {",
                "        if has_host_data(name) {",
                f"            {helper}(name);",
                "        }",
                "    }",
            ]
        )

    for name, struct_type in by_kind.get("struct", []):
        lines.append(f'    if has_host_data("{name}") {{')
        lines.append(f'        struct_constant::<{struct_type}>("{name}");')
        lines.append("    }")

    for name, size_and_align in by_kind.get("bytes", []):
        lines.append(f'    if has_host_data("{name}") {{')
        lines.append(f'        bytes_constant("{name}", {size_and_align});')
        lines.append("    }")

    lines.append("}")
    return "\n".join(lines) + "\n"


def main() -> None:
    """Parses the iOS 6.1 SDK headers and writes `ios/src/iphone_32bit/apple/generated.rs`."""
    sdk_path = Path(sys.argv[1]) if len(sys.argv) > 1 else ios32_headers.DEFAULT_SDK_PATH
    output_path = Path(sys.argv[2]) if len(sys.argv) > 2 else DEFAULT_OUTPUT_PATH

    handwritten_functions, handwritten_data = collect_handwritten_symbols()
    index = ios32_headers.load_sdk_index(sdk_path)

    seen_functions: set[str] = set()
    functions: list[tuple[str, list[tuple[str, str]], str | None]] = []
    seen_constants: set[str] = set()
    constants: list[tuple[str, str, str]] = []

    current_file = ""
    for node in index.root.get("inner", []):
        current_file = declaration_file(node, current_file)
        kind = node.get("kind")
        if kind not in ("FunctionDecl", "VarDecl"):
            continue
        if not is_apple_framework_header(current_file):
            continue
        name = node.get("name", "")
        if not name or name.startswith("_"):
            continue

        if kind == "FunctionDecl":
            if name in handwritten_functions or name in seen_functions:
                continue
            classified = classify_function(index, node)
            if classified is not None:
                seen_functions.add(name)
                functions.append((name, classified[0], classified[1]))
        elif kind == "VarDecl":
            if name in handwritten_data or name in seen_constants:
                continue
            classified_data = classify_data_constant(index, node)
            if classified_data is not None:
                seen_constants.add(name)
                constants.append((name, classified_data[0], classified_data[1]))

    for extra_name in EXTRA_OBJECT_CONSTANTS:
        if extra_name not in handwritten_data and extra_name not in seen_constants:
            seen_constants.add(extra_name)
            constants.append((extra_name, "object", ""))

    functions.sort(key=lambda item: item[0])
    constants.sort(key=lambda item: item[0])
    output_path.write_text(emit_rust(functions, constants))
    print(
        f"wrote {output_path}: {len(functions)} C function wrappers, {len(constants)} data constants",
        file=sys.stderr,
    )


if __name__ == "__main__":
    main()
