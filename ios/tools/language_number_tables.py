#!/usr/bin/env python3
"""Builds `numbers.bin`, `currencies.bin`, and `rbnf.bin` from CLDR 46 and ICU 78 data.

Used by `ios/tools/generate_language_tables.py`.

Uses `language_table_store` for binary encoding and `GBLD` block output, and
`icu_language_extractors` for ICU 78 RBNF extraction.

Main parts, in order: field order constant, `extract_numbers`, `build_numbers`,
`build_currencies`, and `build_rbnf`.
"""

import json
import os
import struct

from icu_language_extractors import IcuResources, extract_icu_rbnf
from language_table_store import (
    CLDR_ROOT,
    OUTPUT_FOLDER,
    PLURAL_CATEGORIES,
    encode_text,
    encode_varint,
    nearest_parent,
    write_block_store,
)

NUMBER_FIELD_ORDER = [
    "decimal",
    "group",
    "currencyDecimal",
    "currencyGroup",
    "minusSign",
    "plusSign",
    "percentSign",
    "perMille",
    "exponential",
    "nan",
    "infinity",
    "timeSeparator",
    "decimal_pattern",
    "percent_pattern",
    "scientific_pattern",
    "currency_pattern",
    "accounting_pattern",
]


def extract_numbers(raw: dict) -> dict:
    """Extracts symbols, patterns, currency unit patterns, and spacing from CLDR `numbers.json`."""
    result: dict = {}
    if "defaultNumberingSystem" in raw:
        result["default_system"] = raw["defaultNumberingSystem"]
    if "minimumGroupingDigits" in raw:
        result["minimum_group"] = int(raw["minimumGroupingDigits"])
    systems: dict[str, dict] = {}
    unit_patterns: dict[str, dict[int, str]] = {}
    spacing: dict[str, tuple[str, str]] = {}

    for key, value in raw.items():
        if not isinstance(value, dict):
            continue
        if key.startswith("symbols-numberSystem-"):
            system_name = key.removeprefix("symbols-numberSystem-")
            target = systems.setdefault(system_name, {})
            for field in NUMBER_FIELD_ORDER[:12]:
                if field in value and isinstance(value[field], str):
                    target[field] = value[field]
        elif key.startswith("decimalFormats-numberSystem-"):
            system_name = key.removeprefix("decimalFormats-numberSystem-")
            if isinstance(value.get("standard"), str):
                systems.setdefault(system_name, {})["decimal_pattern"] = value["standard"]
        elif key.startswith("percentFormats-numberSystem-"):
            system_name = key.removeprefix("percentFormats-numberSystem-")
            if isinstance(value.get("standard"), str):
                systems.setdefault(system_name, {})["percent_pattern"] = value["standard"]
        elif key.startswith("scientificFormats-numberSystem-"):
            system_name = key.removeprefix("scientificFormats-numberSystem-")
            if isinstance(value.get("standard"), str):
                systems.setdefault(system_name, {})["scientific_pattern"] = value["standard"]
        elif key.startswith("currencyFormats-numberSystem-"):
            system_name = key.removeprefix("currencyFormats-numberSystem-")
            target = systems.setdefault(system_name, {})
            if isinstance(value.get("standard"), str):
                target["currency_pattern"] = value["standard"]
            if isinstance(value.get("accounting"), str):
                target["accounting_pattern"] = value["accounting"]
            units = {}
            for unit_key, unit_value in value.items():
                if unit_key.startswith("unitPattern-count-") and isinstance(unit_value, str):
                    category = unit_key.removeprefix("unitPattern-count-")
                    if category in PLURAL_CATEGORIES:
                        units[PLURAL_CATEGORIES[category]] = unit_value
            if units:
                unit_patterns[system_name] = units
            space_raw = value.get("currencySpacing")
            if isinstance(space_raw, dict):
                before = space_raw.get("beforeCurrency", {}).get("insertBetween", "\xa0")
                after = space_raw.get("afterCurrency", {}).get("insertBetween", "\xa0")
                spacing[system_name] = (before, after)

    if systems:
        result["systems"] = systems
    if unit_patterns:
        result["unit_patterns"] = unit_patterns
    if spacing:
        result["spacing"] = spacing
    return result


def build_numbers(overrides: dict[str, str]) -> tuple[int, int]:
    """Builds `numbers.bin` across all CLDR locales."""
    folder = CLDR_ROOT / "cldr-numbers-full/main"
    all_data: dict[str, dict] = {}
    for locale in sorted(os.listdir(folder)):
        file_path = folder / locale / "numbers.json"
        if file_path.is_file():
            raw = json.loads(file_path.read_text(encoding="utf-8"))["main"][locale]["numbers"]
            all_data[locale] = extract_numbers(raw)
    # CLDR root.xml defines fallback `arab` and `arabext` numbering systems omitted from JSON `und`.
    und_systems = all_data.setdefault("und", {}).setdefault("systems", {})
    und_systems.setdefault(
        "arab",
        {
            "decimal": "\u066b",
            "group": "\u066c",
            "minusSign": "\u061c-",
            "percentSign": "\u066a\u061c",
            "exponential": "\u0627\u0633",
            "currency_pattern": "#,##0.00\xa0\u00a4",
        },
    )
    und_systems.setdefault(
        "arabext",
        {
            "decimal": "\u066b",
            "group": "\u066c",
            "minusSign": "\u200e-\u200e",
            "percentSign": "\u066a",
            "exponential": "\u00d7\u06f1\u06f0^",
        },
    )

    available = set(all_data)
    records: dict[str, bytes] = {}
    for locale in sorted(available):
        parent = nearest_parent(locale, available, overrides)
        base = all_data.get(parent, {}) if parent else {}
        current = all_data[locale]
        output = bytearray()
        if "default_system" in current and current["default_system"] != base.get("default_system"):
            output.append(1)
            output += encode_text(current["default_system"])
        if "minimum_group" in current and current["minimum_group"] != base.get("minimum_group"):
            output += bytes([2, current["minimum_group"]])
        base_systems = base.get("systems", {})
        for system_name, fields in sorted(current.get("systems", {}).items()):
            base_fields = base_systems.get(system_name, {})
            changed = {
                field_key: field_value
                for field_key, field_value in fields.items()
                if base_fields.get(field_key) != field_value
            }
            if changed:
                mask = sum((1 << i) for i, name in enumerate(NUMBER_FIELD_ORDER) if name in changed)
                output.append(3)
                output += encode_text(system_name) + struct.pack("<I", mask)
                for name in NUMBER_FIELD_ORDER:
                    if name in changed:
                        output += encode_text(changed[name])
        base_units = base.get("unit_patterns", {})
        for system_name, units in sorted(current.get("unit_patterns", {}).items()):
            if units != base_units.get(system_name):
                output.append(4)
                output += encode_text(system_name) + encode_varint(len(units))
                for category_id, pattern in sorted(units.items()):
                    output += bytes([category_id]) + encode_text(pattern)
        base_spacing = base.get("spacing", {})
        for system_name, pair in sorted(current.get("spacing", {}).items()):
            if pair != base_spacing.get(system_name):
                output.append(5)
                output += encode_text(system_name) + encode_text(pair[0]) + encode_text(pair[1])
        if output:
            output.append(0)
            records[locale] = bytes(output)
    return write_block_store(OUTPUT_FOLDER / "numbers.bin", records)


def build_currencies(overrides: dict[str, str], active_currencies: set[str]) -> tuple[int, int]:
    """Builds `currencies.bin` with symbols, display names, and plural names for active ISO currencies."""
    folder = CLDR_ROOT / "cldr-numbers-full/main"
    all_data: dict[str, dict[str, tuple[str | None, str | None, dict[int, str]]]] = {}
    for locale in sorted(os.listdir(folder)):
        file_path = folder / locale / "currencies.json"
        if not file_path.is_file():
            continue
        raw = json.loads(file_path.read_text(encoding="utf-8"))["main"][locale]["numbers"]["currencies"]
        parsed: dict[str, tuple[str | None, str | None, dict[int, str]]] = {}
        for code, info in raw.items():
            if len(code) != 3 or code not in active_currencies or not isinstance(info, dict):
                continue
            symbol = info.get("symbol")
            display_name = info.get("displayName")
            plurals = {}
            for field, text in info.items():
                if field.startswith("displayName-count-") and isinstance(text, str):
                    category = field.removeprefix("displayName-count-")
                    if category in PLURAL_CATEGORIES:
                        plurals[PLURAL_CATEGORIES[category]] = text
            parsed[code] = (symbol, display_name, plurals)
        all_data[locale] = parsed

    available = set(all_data)
    records: dict[str, bytes] = {}
    for locale in sorted(available):
        parent = nearest_parent(locale, available, overrides)
        base = all_data.get(parent, {}) if parent else {}
        entries = []
        for code, (symbol, display_name, plurals) in sorted(all_data[locale].items()):
            base_symbol, base_name, base_plurals = base.get(code, (None, None, {}))
            symbol_out = symbol if symbol is not None and symbol != base_symbol else None
            name_out = display_name if display_name is not None and display_name != base_name else None
            plurals_out = {
                plural_key: plural_value
                for plural_key, plural_value in plurals.items()
                if base_plurals.get(plural_key) != plural_value
            }
            if symbol_out is not None or name_out is not None or plurals_out:
                entries.append((code, symbol_out, name_out, plurals_out))
        if entries:
            output = bytearray(encode_varint(len(entries)))
            for code, symbol_out, name_out, plurals_out in entries:
                flags = (
                    (1 if symbol_out is not None else 0)
                    | (2 if name_out is not None else 0)
                    | (4 if plurals_out else 0)
                )
                output += code.encode("ascii") + bytes([flags])
                if symbol_out is not None:
                    output += encode_text(symbol_out)
                if name_out is not None:
                    output += encode_text(name_out)
                if plurals_out:
                    output += encode_varint(len(plurals_out))
                    for category_id, text in sorted(plurals_out.items()):
                        output += bytes([category_id]) + encode_text(text)
            records[locale] = bytes(output)
    return write_block_store(OUTPUT_FOLDER / "currencies.bin", records)


def build_rbnf(icu: IcuResources) -> tuple[int, int]:
    """Builds `rbnf.bin` with ICU 78 SpelloutRules and OrdinalRules for all locales."""
    extracted = extract_icu_rbnf(icu)
    records: dict[str, bytes] = {}
    for locale, (spellout_sets, ordinal_sets) in sorted(extracted.items()):
        output = bytearray()
        for tag, rule_sets in [(1, spellout_sets), (2, ordinal_sets)]:
            if not rule_sets:
                continue
            output.append(tag)
            output += encode_varint(len(rule_sets))
            for set_name, rules in rule_sets:
                output += encode_text(set_name) + encode_varint(len(rules))
                for rule_line in rules:
                    output += encode_text(rule_line)
        if output:
            output.append(0)
            records[locale] = bytes(output)
    return write_block_store(OUTPUT_FOLDER / "rbnf.bin", records)
