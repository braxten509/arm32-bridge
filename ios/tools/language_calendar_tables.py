#!/usr/bin/env python3
"""Builds `supplemental.bin` and `dates.bin` from CLDR 46, ICU 78, and IANA tzdata sources.

Used by `ios/tools/generate_language_tables.py`.

Uses `language_table_store`, `icu_language_extractors`, and `astronomical_calendars`.

Main parts, in order: calendar constants, `build_supplemental`, calendar extraction/diffing/TLV
encoding helpers, and `build_dates`.
"""

import json
import os
import struct
from pathlib import Path

import brotli
from astronomical_calendars import compute_lunisolar_table
from icu_language_extractors import (
    IcuResources,
    extract_icu_delimiters,
    extract_icu_duration_units,
    extract_icu_extra_calendars,
    extract_icu_list_patterns,
    extract_metazone_offsets,
    extract_umm_al_qura_table,
)
from language_table_store import (
    BROTLI_QUALITY,
    CLDR_ROOT,
    OUTPUT_FOLDER,
    TZDATA_ROOT,
    encode_string_map,
    encode_text,
    encode_varint,
    nearest_parent,
    read_json,
    write_block_store,
)

CALENDAR_SPECS = [
    (0, "gregorian", "cldr-dates-full", "ca-gregorian.json"),
    (1, "buddhist", "cldr-cal-buddhist-full", "ca-buddhist.json"),
    (2, "japanese", "cldr-cal-japanese-full", "ca-japanese.json"),
    (3, "hebrew", "cldr-cal-hebrew-full", "ca-hebrew.json"),
    (4, "islamic", "cldr-cal-islamic-full", "ca-islamic.json"),
    (5, "islamic-civil", "cldr-cal-islamic-full", "ca-islamic-civil.json"),
    (6, "islamic-tbla", "cldr-cal-islamic-full", "ca-islamic-tbla.json"),
    (7, "islamic-umalqura", "cldr-cal-islamic-full", "ca-islamic-umalqura.json"),
    (8, "persian", "cldr-cal-persian-full", "ca-persian.json"),
    (9, "chinese", "cldr-cal-chinese-full", "ca-chinese.json"),
]

WEEKDAY_KEYS = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"]
WEEKDAY_NUMBERS = {"sun": 1, "mon": 2, "tue": 3, "wed": 4, "thu": 5, "fri": 6, "sat": 7}
STYLE_KEYS = ["short", "medium", "long", "full"]
DAY_PERIOD_KEYS = [
    "am",
    "pm",
    "midnight",
    "noon",
    "morning1",
    "morning2",
    "afternoon1",
    "afternoon2",
    "evening1",
    "evening2",
    "night1",
    "night2",
]
DAY_PERIOD_IDS = {name: index for index, name in enumerate(DAY_PERIOD_KEYS)}
MODERN_JAPANESE_ERAS = {"232", "233", "234", "235", "236"}
MEASUREMENT_CODES = {"metric": 0, "US": 1, "UK": 2}


def parse_minutes(clock: str) -> int:
    """Converts `HH:MM` from CLDR `dayPeriods.json` to minutes after midnight."""
    hours, minutes = clock.split(":")
    return int(hours) * 60 + int(minutes)


def build_supplemental(
    icu: IcuResources,
    overrides: dict[str, str],
    tzdata_root: Path = TZDATA_ROOT,
) -> tuple[bytes, set[str]]:
    """Builds `supplemental.bin` and returns its compressed bytes plus active currency codes."""
    likely = read_json("cldr-core/supplemental/likelySubtags.json")["supplemental"]["likelySubtags"]
    aliases = read_json("cldr-core/supplemental/aliases.json")["supplemental"]["metadata"]["alias"]
    language_aliases = {
        key: info["_replacement"]
        for key, info in aliases["languageAlias"].items()
        if isinstance(info, dict) and "_replacement" in info and " " not in info["_replacement"]
    }
    territory_aliases = {
        key: info["_replacement"]
        for key, info in aliases["territoryAlias"].items()
        if isinstance(info, dict) and "_replacement" in info and " " not in info["_replacement"]
    }
    numbering_raw = read_json("cldr-core/supplemental/numberingSystems.json")["supplemental"]["numberingSystems"]
    numbering_systems = {
        key: info["_digits"]
        for key, info in numbering_raw.items()
        if info.get("_type") == "numeric" and "_digits" in info
    }
    week_raw = read_json("cldr-core/supplemental/weekData.json")["supplemental"]["weekData"]
    first_day = {
        region: WEEKDAY_NUMBERS[day]
        for region, day in week_raw["firstDay"].items()
        if not region.endswith("-alt-variant") and day in WEEKDAY_NUMBERS
    }
    min_days = {region: int(value) for region, value in week_raw["minDays"].items()}
    weekend_regions = sorted(set(week_raw["weekendStart"]) | set(week_raw["weekendEnd"]))
    weekends = {
        region: (
            WEEKDAY_NUMBERS[week_raw["weekendStart"].get(region, "sat")],
            WEEKDAY_NUMBERS[week_raw["weekendEnd"].get(region, "sun")],
        )
        for region in weekend_regions
    }
    time_raw = read_json("cldr-core/supplemental/timeData.json")["supplemental"]["timeData"]
    time_data = {
        region: (info["_preferred"], info["_allowed"])
        for region, info in time_raw.items()
        if isinstance(info, dict) and "_preferred" in info
    }
    measurement_raw = read_json("cldr-core/supplemental/measurementData.json")["supplemental"]["measurementData"][
        "measurementSystem"
    ]
    measurement = {
        region: MEASUREMENT_CODES[name] for region, name in measurement_raw.items() if name in MEASUREMENT_CODES
    }
    calendar_raw = read_json("cldr-core/supplemental/calendarPreferenceData.json")["supplemental"][
        "calendarPreferenceData"
    ]
    calendar_preference = {region: entries[0] for region, entries in calendar_raw.items() if entries}

    currency_raw = read_json("cldr-core/supplemental/currencyData.json")["supplemental"]["currencyData"]
    currency_regions: dict[str, str] = {}
    active_currencies: set[str] = {"XXX"}
    for region, entries in currency_raw["region"].items():
        chosen = None
        for item in entries:
            for code, meta in item.items():
                if isinstance(meta, dict) and "_to" not in meta and meta.get("_tender") != "false":
                    if chosen is None:
                        chosen = code
                    active_currencies.add(code)
        if chosen is not None:
            currency_regions[region] = chosen
    currency_fractions: dict[str, tuple[int, int]] = {}
    for code, meta in currency_raw["fractions"].items():
        if code == "DEFAULT":
            continue
        digits = int(meta.get("_digits", 2))
        cash_digits = int(meta.get("_cashDigits", digits))
        if digits != 2 or cash_digits != 2:
            currency_fractions[code] = (digits, cash_digits)
        active_currencies.add(code)

    meta_raw = read_json("cldr-core/supplemental/metaZones.json")["supplemental"]["metaZones"]["metazoneInfo"][
        "timezone"
    ]
    metazone_map: dict[str, str] = {}

    def walk_zones(prefix: str, node: object) -> None:
        if isinstance(node, list):
            for entry in reversed(node):
                used = entry.get("usesMetazone") if isinstance(entry, dict) else None
                if used and "_to" not in used and "_mzone" in used:
                    metazone_map[prefix] = used["_mzone"]
                    return
        elif isinstance(node, dict):
            for key, child in node.items():
                joined = f"{prefix}/{key}" if prefix else key
                walk_zones(joined, child)

    walk_zones("", meta_raw)
    metazone_offsets, zone_territories, golden_zones, zone_links = extract_metazone_offsets(CLDR_ROOT, tzdata_root)
    for alias_zone, target_zone in sorted(zone_links.items()):
        if alias_zone in metazone_map and target_zone not in metazone_map:
            metazone_map[target_zone] = metazone_map[alias_zone]
        elif target_zone in metazone_map and alias_zone not in metazone_map:
            metazone_map[alias_zone] = metazone_map[target_zone]

    day_periods_raw = read_json("cldr-core/supplemental/dayPeriods.json")["supplemental"]["dayPeriodRuleSet"]
    day_period_rules: dict[str, list[tuple[int, int, int]]] = {}
    for language, rules in day_periods_raw.items():
        parsed_rules = []
        for period_name, spec in rules.items():
            if period_name not in DAY_PERIOD_IDS:
                continue
            period_id = DAY_PERIOD_IDS[period_name]
            if "_at" in spec:
                minute = parse_minutes(spec["_at"])
                parsed_rules.append((period_id, minute, minute))
            elif "_from" in spec and "_before" in spec:
                parsed_rules.append((period_id, parse_minutes(spec["_from"]), parse_minutes(spec["_before"])))
        if parsed_rules:
            day_period_rules[language] = parsed_rules

    available_locales = sorted(
        name.replace("-", "_") for name in os.listdir(CLDR_ROOT / "cldr-dates-full/main") if name not in ("root", "und")
    )

    output = bytearray()
    output += encode_string_map(overrides)
    output += encode_string_map(likely)
    output += encode_string_map(language_aliases)
    output += encode_string_map(territory_aliases)
    output += encode_string_map(numbering_systems)

    output += encode_varint(len(first_day))
    for region in sorted(first_day):
        output += encode_text(region) + bytes([first_day[region]])
    output += encode_varint(len(min_days))
    for region in sorted(min_days):
        output += encode_text(region) + bytes([min_days[region]])
    output += encode_varint(len(weekends))
    for region in sorted(weekends):
        start_day, end_day = weekends[region]
        output += encode_text(region) + bytes([start_day, end_day])

    output += encode_varint(len(time_data))
    for region in sorted(time_data):
        preferred, allowed = time_data[region]
        output += encode_text(region) + encode_text(preferred) + encode_text(allowed)

    output += encode_varint(len(measurement))
    for region in sorted(measurement):
        output += encode_text(region) + bytes([measurement[region]])

    output += encode_string_map(calendar_preference)
    output += encode_string_map(currency_regions)

    output += encode_varint(len(currency_fractions))
    for code in sorted(currency_fractions):
        digits, cash_digits = currency_fractions[code]
        output += encode_text(code) + bytes([digits, cash_digits])

    output += encode_string_map(metazone_map)

    output += encode_varint(len(day_period_rules))
    for language in sorted(day_period_rules):
        entries = day_period_rules[language]
        output += encode_text(language) + encode_varint(len(entries))
        for period_id, start_minute, end_minute in entries:
            output += struct.pack("<BHH", period_id, start_minute, end_minute)

    quotes = extract_icu_delimiters(icu, overrides)
    output += encode_varint(len(quotes))
    for locale in sorted(quotes):
        begin, end, alternate_begin, alternate_end = quotes[locale]
        output += (
            encode_text(locale)
            + encode_text(begin)
            + encode_text(end)
            + encode_text(alternate_begin)
            + encode_text(alternate_end)
        )

    list_patterns = extract_icu_list_patterns(icu, overrides)
    output += encode_varint(len(list_patterns))
    for locale in sorted(list_patterns):
        styles = list_patterns[locale]
        output += encode_text(locale) + encode_varint(len(styles))
        for style_id, (pair, start, middle, end) in sorted(styles.items()):
            output += (
                bytes([style_id]) + encode_text(pair) + encode_text(start) + encode_text(middle) + encode_text(end)
            )

    output += encode_varint(len(available_locales))
    for locale in available_locales:
        output += encode_text(locale)

    duration_units = extract_icu_duration_units(icu, overrides)
    output += encode_varint(len(duration_units))
    for locale in sorted(duration_units):
        slots = duration_units[locale]
        output += encode_text(locale) + encode_varint(len(slots))
        for slot_index, plurals in sorted(slots.items()):
            output += bytes([slot_index]) + encode_varint(len(plurals))
            for category_id, template in sorted(plurals.items()):
                output += bytes([category_id]) + encode_text(template)

    output += encode_varint(len(metazone_offsets))
    for metazone in sorted(metazone_offsets):
        standard_offset, daylight_offset = metazone_offsets[metazone]
        output += encode_text(metazone) + struct.pack("<ii", standard_offset, daylight_offset)
    output += encode_string_map(zone_territories)

    epoch_days, start_year, umm_masks = extract_umm_al_qura_table(icu)
    output += struct.pack("<iHH", epoch_days, start_year, len(umm_masks))
    for mask in umm_masks:
        output += struct.pack("<H", mask)

    for utc_offset in (8.0, 9.0):
        lunisolar = compute_lunisolar_table(1900, 2100, utc_offset)
        output += struct.pack("<hH", 1900, len(lunisolar))
        for new_year_day, month_mask, leap_month in lunisolar:
            output += struct.pack("<iHB", new_year_day, month_mask, leap_month)

    output += encode_string_map(golden_zones)
    output += encode_string_map(zone_links)

    packed = brotli.compress(bytes(output), quality=BROTLI_QUALITY)
    (OUTPUT_FOLDER / "supplemental.bin").write_bytes(packed)
    return packed, active_currencies


def format_value(entry: object) -> str:
    """Extracts the pattern string from a CLDR format value (plain string or `_value` map)."""
    if isinstance(entry, dict):
        return str(entry.get("_value", ""))
    return str(entry)


def extract_calendar(raw: dict, calendar_name: str) -> dict:
    """Extracts the normalized dictionary for one CLDR calendar."""
    result: dict = {}
    if "dateFormats" in raw:
        result["date_formats"] = [format_value(raw["dateFormats"].get(key, "")) for key in STYLE_KEYS]
    if "timeFormats" in raw:
        result["time_formats"] = [format_value(raw["timeFormats"].get(key, "")) for key in STYLE_KEYS]
    date_time = raw.get("dateTimeFormats", {})
    if date_time:
        result["date_time_formats"] = [format_value(date_time.get(key, "")) for key in STYLE_KEYS]
        at_standard = raw.get("dateTimeFormats-atTime", {}).get("standard", {})
        if at_standard:
            result["date_time_at_formats"] = [format_value(at_standard.get(key, "")) for key in STYLE_KEYS]
        available = {
            key: value
            for key, value in date_time.get("availableFormats", {}).items()
            if isinstance(value, str) and "-count-" not in key
        }
        if available:
            result["available_formats"] = available
        intervals_raw = date_time.get("intervalFormats", {})
        if "intervalFormatFallback" in intervals_raw:
            result["interval_fallback"] = intervals_raw["intervalFormatFallback"]
        intervals: dict[tuple[str, str], str] = {}
        for skeleton, group in intervals_raw.items():
            if skeleton == "intervalFormatFallback" or not isinstance(group, dict):
                continue
            for difference_letter, pattern in group.items():
                if len(difference_letter) == 1 and isinstance(pattern, str):
                    intervals[(skeleton, difference_letter)] = pattern
        if intervals:
            result["interval_formats"] = intervals

    months_raw = raw.get("months", {})
    months: dict[int, dict[int, str]] = {}
    for context_offset, context in enumerate(["format", "stand-alone"]):
        for width_offset, width in enumerate(["wide", "abbreviated", "narrow"]):
            table = months_raw.get(context, {}).get(width, {})
            entries = {int(key): value for key, value in table.items() if key.isdigit() and isinstance(value, str)}
            if calendar_name == "hebrew" and isinstance(table.get("7-yeartype-leap"), str):
                entries[14] = table["7-yeartype-leap"]
            if entries:
                months[context_offset * 3 + width_offset] = entries
    if months:
        result["months"] = months

    days_raw = raw.get("days", {})
    days: dict[int, list[str]] = {}
    for context_offset, context in enumerate(["format", "stand-alone"]):
        for width_offset, width in enumerate(["wide", "abbreviated", "short", "narrow"]):
            table = days_raw.get(context, {}).get(width, {})
            if table:
                days[context_offset * 4 + width_offset] = [str(table.get(key, "")) for key in WEEKDAY_KEYS]
    if days:
        result["days"] = days

    quarters_raw = raw.get("quarters", {})
    quarters: dict[int, list[str]] = {}
    for context_offset, context in enumerate(["format", "stand-alone"]):
        for width_offset, width in enumerate(["wide", "abbreviated"]):
            table = quarters_raw.get(context, {}).get(width, {})
            if table:
                quarters[context_offset * 2 + width_offset] = [str(table.get(str(index), "")) for index in range(1, 5)]
    if quarters:
        result["quarters"] = quarters

    eras_raw = raw.get("eras", {})
    eras: dict[int, dict[int, str]] = {}
    for width_offset, width_key in enumerate(["eraAbbr", "eraNames", "eraNarrow"]):
        table = eras_raw.get(width_key, {})
        entries = {}
        for key, value in table.items():
            if not key.isdigit() or not isinstance(value, str):
                continue
            if calendar_name == "japanese" and key not in MODERN_JAPANESE_ERAS:
                continue
            entries[int(key)] = value
        if entries:
            eras[width_offset] = entries
    if eras:
        result["eras"] = eras

    periods_raw = raw.get("dayPeriods", {})
    periods: dict[int, dict[int, str]] = {}
    for context_offset, context in enumerate(["format", "stand-alone"]):
        for width_offset, width in enumerate(["abbreviated", "wide", "narrow"]):
            table = periods_raw.get(context, {}).get(width, {})
            entries = {
                DAY_PERIOD_IDS[key]: value
                for key, value in table.items()
                if key in DAY_PERIOD_IDS and isinstance(value, str)
            }
            if entries:
                periods[context_offset * 3 + width_offset] = entries
    if periods:
        result["day_periods"] = periods

    return result


def diff_calendar(current: dict, base: dict | None) -> dict:
    """Keeps only calendar fields that differ from `base`."""
    if not base:
        return current
    diff: dict = {}
    for key in ["date_formats", "time_formats", "date_time_formats", "date_time_at_formats"]:
        if key in current and current[key] != base.get(key):
            diff[key] = current[key]
    if "interval_fallback" in current and current["interval_fallback"] != base.get("interval_fallback"):
        diff["interval_fallback"] = current["interval_fallback"]
    for key in ["available_formats", "interval_formats"]:
        if key in current:
            base_map = base.get(key, {})
            changed = {item_key: value for item_key, value in current[key].items() if base_map.get(item_key) != value}
            if changed:
                diff[key] = changed
    for key in ["months", "eras", "day_periods"]:
        if key in current:
            base_groups = base.get(key, {})
            changed_groups = {}
            for group_id, group_map in current[key].items():
                if group_map != base_groups.get(group_id):
                    changed_groups[group_id] = group_map
            if changed_groups:
                diff[key] = changed_groups
    for key in ["days", "quarters"]:
        if key in current:
            base_groups = base.get(key, {})
            changed_groups = {
                group_id: values for group_id, values in current[key].items() if values != base_groups.get(group_id)
            }
            if changed_groups:
                diff[key] = changed_groups
    return diff


def encode_calendar_diff(calendar_id: int, diff: dict) -> bytes:
    """Encodes one calendar diff into binary TLV records."""
    output = bytearray([calendar_id])
    for tag, key in [
        (1, "date_formats"),
        (2, "time_formats"),
        (3, "date_time_formats"),
        (4, "date_time_at_formats"),
    ]:
        if key in diff:
            values = diff[key]
            mask = sum((1 << i) for i, item in enumerate(values) if item)
            output.append(tag)
            output.append(mask)
            for item in values:
                if item:
                    output += encode_text(item)
    for group_id, mapping in sorted(diff.get("months", {}).items()):
        output += bytes([5, group_id]) + encode_varint(len(mapping))
        for month_number, name in sorted(mapping.items()):
            output += bytes([month_number]) + encode_text(name)
    for group_id, values in sorted(diff.get("days", {}).items()):
        output += bytes([6, group_id])
        for name in values:
            output += encode_text(name)
    for group_id, values in sorted(diff.get("quarters", {}).items()):
        output += bytes([7, group_id])
        for name in values:
            output += encode_text(name)
    for width_id, mapping in sorted(diff.get("eras", {}).items()):
        output += bytes([8, width_id]) + encode_varint(len(mapping))
        for era_number, name in sorted(mapping.items()):
            output += encode_varint(era_number) + encode_text(name)
    for group_id, mapping in sorted(diff.get("day_periods", {}).items()):
        output += bytes([9, group_id]) + encode_varint(len(mapping))
        for period_id, name in sorted(mapping.items()):
            output += bytes([period_id]) + encode_text(name)
    if "available_formats" in diff:
        output.append(10)
        output += encode_string_map(diff["available_formats"])
    if "interval_fallback" in diff:
        output.append(11)
        output += encode_text(diff["interval_fallback"])
    if "interval_formats" in diff:
        items = diff["interval_formats"]
        output.append(12)
        output += encode_varint(len(items))
        for (skeleton, difference_letter), pattern in sorted(items.items()):
            output += encode_text(skeleton) + bytes([ord(difference_letter)]) + encode_text(pattern)
    output.append(0)
    return bytes(output)


def build_dates(icu: IcuResources, overrides: dict[str, str]) -> tuple[int, int]:
    """Builds `dates.bin` across all locales and supported calendars."""
    locale_calendars: dict[str, dict[int, dict]] = {}
    for calendar_id, calendar_name, package, filename in CALENDAR_SPECS:
        folder = CLDR_ROOT / package / "main"
        for locale in sorted(os.listdir(folder)):
            file_path = folder / locale / filename
            if not file_path.is_file():
                continue
            raw = json.loads(file_path.read_text(encoding="utf-8"))["main"][locale]["dates"]["calendars"].get(
                calendar_name
            )
            if raw:
                locale_calendars.setdefault(locale, {})[calendar_id] = extract_calendar(raw, calendar_name)
    for locale, extra_map in extract_icu_extra_calendars(icu).items():
        for calendar_id, calendar_dict in extra_map.items():
            locale_calendars.setdefault(locale, {})[calendar_id] = calendar_dict

    available = set(locale_calendars)
    records: dict[str, bytes] = {}
    for locale in sorted(available):
        parent = nearest_parent(locale, available, overrides)
        parent_calendars = locale_calendars.get(parent, {}) if parent else {}
        gregorian = locale_calendars[locale].get(0)
        islamic_base = locale_calendars[locale].get(4)
        encoded_calendars = []
        for calendar_id, calendar_data in sorted(locale_calendars[locale].items()):
            if calendar_id == 0:
                base = parent_calendars.get(0)
            elif calendar_id in (5, 6, 7):
                base = islamic_base if islamic_base is not None else parent_calendars.get(calendar_id)
            else:
                base = parent_calendars.get(calendar_id)
            diff = diff_calendar(calendar_data, base)
            if calendar_id != 0 and gregorian is not None:
                # Drop fields identical to the same locale's Gregorian calendar (resolved tag-by-tag at runtime).
                for shared_key in (
                    "days",
                    "quarters",
                    "day_periods",
                    "time_formats",
                    "date_time_formats",
                    "date_time_at_formats",
                    "interval_fallback",
                ):
                    if shared_key in diff and diff[shared_key] == gregorian.get(shared_key):
                        del diff[shared_key]
            if diff:
                encoded_calendars.append(encode_calendar_diff(calendar_id, diff))
        if encoded_calendars:
            records[locale] = encode_varint(len(encoded_calendars)) + b"".join(encoded_calendars)
    return write_block_store(OUTPUT_FOLDER / "dates.bin", records)
