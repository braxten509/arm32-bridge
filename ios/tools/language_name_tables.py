#!/usr/bin/env python3
"""Builds `names.bin` and `timezones.bin` from CLDR 46 locale display names and time-zone data.

Used by `ios/tools/generate_language_tables.py`.

Uses `language_table_store` for binary encoding, CLDR parent-locale deduplication, and `GBLD`
block storage.

Main parts, in order: `build_names` and `build_timezones`.
"""

import json
import os

from language_table_store import (
    CLDR_ROOT,
    OUTPUT_FOLDER,
    SUPPRESSED_SENTINEL,
    encode_string_map,
    encode_text,
    encode_varint,
    nearest_parent,
    write_block_store,
)


def build_names(overrides: dict[str, str]) -> tuple[int, int]:
    """Builds `names.bin` with language, territory, script, and calendar display names."""
    folder = CLDR_ROOT / "cldr-localenames-full/main"
    active_languages = {name.split("-")[0] for name in os.listdir(CLDR_ROOT / "cldr-dates-full/main")}
    all_data: dict[str, dict] = {}
    for locale in sorted(os.listdir(folder)):
        entry: dict = {}
        display_path = folder / locale / "localeDisplayNames.json"
        if display_path.is_file():
            display_names = json.loads(display_path.read_text(encoding="utf-8"))["main"][locale]["localeDisplayNames"]
            pattern = display_names.get("localeDisplayPattern", {})
            for field in ["localePattern", "localeSeparator", "localeKeyTypePattern"]:
                if field in pattern:
                    entry[field] = pattern[field]
            calendars = display_names.get("types", {}).get("calendar", {})
            if calendars:
                entry["calendars"] = {
                    calendar_key: calendar_name
                    for calendar_key, calendar_name in calendars.items()
                    if isinstance(calendar_name, str)
                }
        for section, filename in [
            ("languages", "languages.json"),
            ("territories", "territories.json"),
            ("scripts", "scripts.json"),
        ]:
            path = folder / locale / filename
            if path.is_file():
                table = json.loads(path.read_text(encoding="utf-8"))["main"][locale]["localeDisplayNames"][section]
                cleaned = {}
                alt_variants = {}
                alt_shorts = {}
                alt_menus = {}
                for key, value in table.items():
                    if not isinstance(value, str):
                        continue
                    if "-alt-" in key:
                        base_key, suffix = key.split("-alt-", 1)
                        if section == "territories" and suffix == "variant":
                            alt_variants[base_key] = value
                        elif section == "territories" and suffix == "short":
                            alt_shorts[base_key] = value
                        elif section == "languages" and suffix == "menu":
                            alt_menus[base_key] = value
                        continue
                    if section == "languages":
                        base = key.split("-")[0]
                        if len(base) > 2 and base not in active_languages:
                            continue
                    cleaned[key] = value
                if cleaned:
                    entry[section] = cleaned
                if alt_variants:
                    entry["territory_variants"] = alt_variants
                if alt_shorts:
                    entry["territory_shorts"] = alt_shorts
                if alt_menus:
                    entry["language_menus"] = alt_menus
        all_data[locale] = entry

    available = set(all_data)
    records: dict[str, bytes] = {}
    for locale in sorted(available):
        parent = nearest_parent(locale, available, overrides)
        base = all_data.get(parent, {}) if parent else {}
        current = all_data[locale]
        output = bytearray()
        for tag, field in [(1, "localePattern"), (2, "localeSeparator"), (3, "localeKeyTypePattern")]:
            if field in current and current[field] != base.get(field):
                output.append(tag)
                output += encode_text(current[field])
        for tag, section in [
            (4, "languages"),
            (5, "territories"),
            (6, "scripts"),
            (7, "calendars"),
            (8, "territory_variants"),
            (9, "territory_shorts"),
            (10, "language_menus"),
        ]:
            if section in current:
                base_map = base.get(section, {})
                changed = {
                    entry_key: entry_value
                    for entry_key, entry_value in current[section].items()
                    if base_map.get(entry_key) != entry_value
                }
                if changed:
                    output.append(tag)
                    output += encode_string_map(changed)
        if output:
            output.append(0)
            records[locale] = bytes(output)
    return write_block_store(OUTPUT_FOLDER / "names.bin", records)


def build_timezones(overrides: dict[str, str]) -> tuple[int, int]:
    """Builds `timezones.bin` with GMT formats, metazone names, and exemplar cities."""
    folder = CLDR_ROOT / "cldr-dates-full/main"
    all_data: dict[str, dict] = {}
    for locale in sorted(os.listdir(folder)):
        file_path = folder / locale / "timeZoneNames.json"
        if not file_path.is_file():
            continue
        raw = json.loads(file_path.read_text(encoding="utf-8"))["main"][locale]["dates"]["timeZoneNames"]
        entry: dict = {}
        for field in [
            "gmtFormat",
            "gmtZeroFormat",
            "hourFormat",
            "regionFormat",
            "regionFormat-type-standard",
            "regionFormat-type-daylight",
            "fallbackFormat",
        ]:
            if field in raw and isinstance(raw[field], str):
                entry[field] = raw[field]
        metazones: dict[str, list[str | None]] = {}
        for metazone_name, metazone_value in raw.get("metazone", {}).items():
            if not isinstance(metazone_value, dict):
                continue
            slots: list[str | None] = []
            for width in ["long", "short"]:
                group = metazone_value.get(width, {})
                for kind in ["standard", "daylight", "generic"]:
                    text = group.get(kind)
                    if text == "\u2205\u2205\u2205":
                        slots.append(SUPPRESSED_SENTINEL)
                    elif isinstance(text, str):
                        slots.append(text)
                    else:
                        slots.append(None)
            if any(slot is not None for slot in slots):
                metazones[metazone_name] = slots
        if metazones:
            entry["metazones"] = metazones
        cities: dict[str, str] = {}
        zone_overrides: dict[str, list[str | None]] = {}

        def walk_zone_tree(
            prefix: str,
            node: object,
            target_cities: dict[str, str],
            target_overrides: dict[str, list[str | None]],
        ) -> None:
            if not isinstance(node, dict):
                return
            city = node.get("exemplarCity")
            if isinstance(city, str) and prefix:
                target_cities[prefix] = city
            if prefix and ("long" in node or "short" in node):
                zone_slots: list[str | None] = []
                for width in ["long", "short"]:
                    group = node.get(width, {})
                    if not isinstance(group, dict):
                        group = {}
                    for kind in ["standard", "daylight", "generic"]:
                        text = group.get(kind)
                        if text == "\u2205\u2205\u2205":
                            zone_slots.append(SUPPRESSED_SENTINEL)
                        elif isinstance(text, str):
                            zone_slots.append(text)
                        else:
                            zone_slots.append(None)
                if any(slot is not None for slot in zone_slots):
                    target_overrides[prefix] = zone_slots
            for key, child in node.items():
                if key not in ("exemplarCity", "long", "short"):
                    walk_zone_tree(f"{prefix}/{key}" if prefix else key, child, target_cities, target_overrides)

        walk_zone_tree("", raw.get("zone", {}), cities, zone_overrides)
        if cities:
            entry["cities"] = cities
        if zone_overrides:
            entry["zone_overrides"] = zone_overrides
        all_data[locale] = entry

    available = set(all_data)
    records: dict[str, bytes] = {}
    for locale in sorted(available):
        parent = nearest_parent(locale, available, overrides)
        base = all_data.get(parent, {}) if parent else {}
        current = all_data[locale]
        output = bytearray()
        for tag, field in [
            (1, "gmtFormat"),
            (2, "gmtZeroFormat"),
            (3, "hourFormat"),
            (4, "regionFormat"),
            (5, "regionFormat-type-standard"),
            (6, "regionFormat-type-daylight"),
            (7, "fallbackFormat"),
        ]:
            if field in current and current[field] != base.get(field):
                output.append(tag)
                output += encode_text(current[field])
        base_metazones = base.get("metazones", {})
        changed_metazones = {}
        current_metazones = current.get("metazones", {})
        for metazone_name in sorted(set(current_metazones) | set(base_metazones)):
            slots = current_metazones.get(metazone_name, [None] * 6)
            base_slots = base_metazones.get(metazone_name, [None] * 6)
            diff_slots: list[str | None] = []
            for i in range(6):
                current_value = slots[i]
                parent_value = base_slots[i]
                if current_value == parent_value:
                    diff_slots.append(None)
                elif current_value is None and parent_value is not None and parent_value != SUPPRESSED_SENTINEL:
                    diff_slots.append(SUPPRESSED_SENTINEL)
                else:
                    diff_slots.append(current_value)
            if any(slot is not None for slot in diff_slots):
                changed_metazones[metazone_name] = diff_slots
        if changed_metazones:
            output.append(8)
            output += encode_varint(len(changed_metazones))
            for metazone_name, slots in sorted(changed_metazones.items()):
                mask = sum((1 << i) for i, slot in enumerate(slots) if slot is not None)
                output += encode_text(metazone_name) + bytes([mask])
                for slot in slots:
                    if slot is not None:
                        output += encode_text(slot)
        base_cities = base.get("cities", {})
        changed_cities = {
            zone_id: city_name
            for zone_id, city_name in current.get("cities", {}).items()
            if base_cities.get(zone_id) != city_name
        }
        if changed_cities:
            output.append(9)
            output += encode_string_map(changed_cities)
        base_overrides = base.get("zone_overrides", {})
        changed_overrides = {}
        current_overrides = current.get("zone_overrides", {})
        for zone_id in sorted(set(current_overrides) | set(base_overrides)):
            slots = current_overrides.get(zone_id, [None] * 6)
            base_slots = base_overrides.get(zone_id, [None] * 6)
            diff_slots: list[str | None] = []
            for i in range(6):
                current_value = slots[i]
                parent_value = base_slots[i]
                if current_value == parent_value:
                    diff_slots.append(None)
                elif current_value is None and parent_value is not None and parent_value != SUPPRESSED_SENTINEL:
                    diff_slots.append(SUPPRESSED_SENTINEL)
                else:
                    diff_slots.append(current_value)
            if any(slot is not None for slot in diff_slots):
                changed_overrides[zone_id] = diff_slots
        if changed_overrides:
            output.append(10)
            output += encode_varint(len(changed_overrides))
            for zone_id, slots in sorted(changed_overrides.items()):
                mask = sum((1 << i) for i, slot in enumerate(slots) if slot is not None)
                output += encode_text(zone_id) + bytes([mask])
                for slot in slots:
                    if slot is not None:
                        output += encode_text(slot)
        if output:
            output.append(0)
            records[locale] = bytes(output)
    return write_block_store(OUTPUT_FOLDER / "timezones.bin", records)
