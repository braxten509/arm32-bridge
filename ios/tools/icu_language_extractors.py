#!/usr/bin/env python3
"""Extracts Unicode-licensed ICU 78 data and astronomical calendar tables for Game Bridge.

Used by `ios/tools/generate_language_tables.py` to supply RBNF rules, pluralized duration units,
localized list patterns, typographic delimiters, Umm al-Qura month lengths, extra calendar
names, metazone UTC offsets, and Meeus Chinese/Dangi calendar tables.

Uses host `libicuuc.so` and `libicui18n.so` (Unicode-3.0 license, see
`docs/licenses/unicode_cldr.txt`), CLDR `metaZones.json`, and host tzdata (`zoneinfo`).

Main parts, in order: ICU C-API wrapper, locale-tag helpers, delimiters/lists/units/RBNF/calendar
extractors, metazone/territory extractors, and Umm al-Qura + Meeus Chinese/Dangi table builders.
"""

import ctypes
import json
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

PLURAL_CATEGORIES = {"zero": 0, "one": 1, "two": 2, "few": 3, "many": 4, "other": 5}
LIST_STYLE_KEYS = [(0, "standard"), (1, "unit"), (2, "unit-short"), (3, "unit-narrow")]
UNIT_WIDTH_KEYS = [(0, "units"), (1, "unitsShort"), (2, "unitsNarrow")]
DURATION_UNIT_NAMES = ["year", "month", "week", "day", "hour", "minute", "second"]
EXTRA_CALENDARS = [(10, "indian"), (11, "coptic"), (12, "ethiopic"), (13, "dangi")]
ZONE_TAB_NAME = "zone1970.tab"
EXPECTED_ICU_MAJOR = 78


class IcuResources:
    """Thin ctypes wrapper around pinned ICU 78 resource bundle and calendar C APIs."""

    def __init__(self, expected_version: tuple[int, int, int, int] = (78, 3, 0, 0)) -> None:
        try:
            self.core = ctypes.CDLL(f"libicuuc.so.{EXPECTED_ICU_MAJOR}")
            self.i18n = ctypes.CDLL(f"libicui18n.so.{EXPECTED_ICU_MAJOR}")
        except OSError as error:
            raise RuntimeError(
                f"Missing pinned ICU {expected_version[0]}.{expected_version[1]} shared libraries "
                f"(libicuuc.so.{EXPECTED_ICU_MAJOR} / libicui18n.so.{EXPECTED_ICU_MAJOR}): {error}"
            ) from error
        self.core.u_getVersion_78.argtypes = [ctypes.POINTER(ctypes.c_uint8)]
        version_buffer = (ctypes.c_uint8 * 4)()
        self.core.u_getVersion_78(version_buffer)
        actual_version = tuple(int(part) for part in version_buffer)
        if actual_version != expected_version:
            raise RuntimeError(f"ICU runtime version is {actual_version}, expected pinned {expected_version}")
        self.core.ures_open_78.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.POINTER(ctypes.c_int)]
        self.core.ures_open_78.restype = ctypes.c_void_p
        self.core.ures_openDirect_78.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.POINTER(ctypes.c_int)]
        self.core.ures_openDirect_78.restype = ctypes.c_void_p
        self.core.ures_close_78.argtypes = [ctypes.c_void_p]
        self.core.ures_getByKey_78.argtypes = [
            ctypes.c_void_p,
            ctypes.c_char_p,
            ctypes.c_void_p,
            ctypes.POINTER(ctypes.c_int),
        ]
        self.core.ures_getByKey_78.restype = ctypes.c_void_p
        self.core.ures_getByIndex_78.argtypes = [
            ctypes.c_void_p,
            ctypes.c_int,
            ctypes.c_void_p,
            ctypes.POINTER(ctypes.c_int),
        ]
        self.core.ures_getByIndex_78.restype = ctypes.c_void_p
        self.core.ures_getSize_78.argtypes = [ctypes.c_void_p]
        self.core.ures_getSize_78.restype = ctypes.c_int
        self.core.ures_getKey_78.argtypes = [ctypes.c_void_p]
        self.core.ures_getKey_78.restype = ctypes.c_char_p
        self.core.ures_getString_78.argtypes = [
            ctypes.c_void_p,
            ctypes.POINTER(ctypes.c_int),
            ctypes.POINTER(ctypes.c_int),
        ]
        self.core.ures_getString_78.restype = ctypes.c_void_p

        self.i18n.ucal_open_78.argtypes = [
            ctypes.c_void_p,
            ctypes.c_int,
            ctypes.c_char_p,
            ctypes.c_int,
            ctypes.POINTER(ctypes.c_int),
        ]
        self.i18n.ucal_open_78.restype = ctypes.c_void_p
        self.i18n.ucal_close_78.argtypes = [ctypes.c_void_p]
        self.i18n.ucal_clear_78.argtypes = [ctypes.c_void_p]
        self.i18n.ucal_setDate_78.argtypes = [
            ctypes.c_void_p,
            ctypes.c_int,
            ctypes.c_int,
            ctypes.c_int,
            ctypes.POINTER(ctypes.c_int),
        ]
        self.i18n.ucal_getMillis_78.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_int)]
        self.i18n.ucal_getMillis_78.restype = ctypes.c_double

    def open_direct(self, package: bytes | None, locale: str) -> ctypes.c_void_p | None:
        status = ctypes.c_int(0)
        handle = self.core.ures_openDirect_78(package, locale.encode("ascii"), ctypes.byref(status))
        if not handle or status.value > 0:
            if handle:
                self.core.ures_close_78(handle)
            return None
        return handle

    def get_key(self, parent: ctypes.c_void_p, key: str) -> ctypes.c_void_p | None:
        status = ctypes.c_int(0)
        child = self.core.ures_getByKey_78(parent, key.encode("ascii"), None, ctypes.byref(status))
        if not child or status.value > 0:
            if child:
                self.core.ures_close_78(child)
            return None
        return child

    def read_string(self, handle: ctypes.c_void_p) -> str | None:
        length = ctypes.c_int(0)
        status = ctypes.c_int(0)
        pointer = self.core.ures_getString_78(handle, ctypes.byref(length), ctypes.byref(status))
        if not pointer or status.value > 0:
            return None
        return ctypes.string_at(pointer, length.value * 2).decode("utf-16-le")

    def read_string_child(self, parent: ctypes.c_void_p, key: str) -> str | None:
        child = self.get_key(parent, key)
        if not child:
            return None
        text = self.read_string(child)
        self.core.ures_close_78(child)
        return text

    def installed_locales(self, package: bytes | None) -> list[str]:
        index_handle = self.open_direct(package, "res_index")
        if not index_handle:
            return []
        installed = self.get_key(index_handle, "InstalledLocales")
        locales: list[str] = []
        if installed:
            count = self.core.ures_getSize_78(installed)
            for i in range(count):
                status = ctypes.c_int(0)
                child = self.core.ures_getByIndex_78(installed, i, None, ctypes.byref(status))
                if child:
                    raw_key = self.core.ures_getKey_78(child)
                    if raw_key:
                        locales.append(raw_key.decode("ascii"))
                    self.core.ures_close_78(child)
            self.core.ures_close_78(installed)
        self.core.ures_close_78(index_handle)
        return locales


def normalize_tag(icu_locale: str) -> str:
    """Converts an ICU locale name (`root`, `zh_Hant_HK`) into a CLDR hyphen tag."""
    if icu_locale == "root":
        return "und"
    return icu_locale.replace("_", "-")


def parent_tag(locale: str, overrides: dict[str, str]) -> str | None:
    """Returns the CLDR parent tag of `locale`, or `None` for `und`."""
    if locale in ("und", "root"):
        return None
    if locale in overrides:
        return overrides[locale]
    if "-" in locale:
        return locale.rsplit("-", 1)[0]
    return "und"


def nearest_available_parent(locale: str, available: set[str], overrides: dict[str, str]) -> str | None:
    """Walks `parent_tag` until an ancestor present in `available` is found."""
    cursor = parent_tag(locale, overrides)
    while cursor is not None:
        if cursor in available:
            return cursor
        cursor = parent_tag(cursor, overrides)
    return None


def extract_icu_delimiters(icu: IcuResources, overrides: dict[str, str]) -> dict[str, tuple[str, str, str, str]]:
    """Extracts parent-deduplicated quotation marks for all ICU locales."""
    locales = ["root", *icu.installed_locales(None)]
    resolved: dict[str, tuple[str, str, str, str]] = {}
    raw_partial: dict[str, dict[str, str]] = {}
    fields = ["quotationStart", "quotationEnd", "alternateQuotationStart", "alternateQuotationEnd"]
    for icu_name in locales:
        handle = icu.open_direct(None, icu_name)
        if not handle:
            continue
        section = icu.get_key(handle, "delimiters")
        if section:
            values = {}
            for field in fields:
                text = icu.read_string_child(section, field)
                if text:
                    values[field] = text
            if values:
                raw_partial[normalize_tag(icu_name)] = values
            icu.core.ures_close_78(section)
        icu.core.ures_close_78(handle)

    all_tags = sorted(raw_partial, key=lambda item: (0 if item == "und" else item.count("-") + 1, item))
    for tag in all_tags:
        parent = nearest_available_parent(tag, set(resolved), overrides)
        base = resolved.get(parent, ("\u201c", "\u201d", "\u2018", "\u2019"))
        entry = raw_partial[tag]
        merged = tuple(entry.get(field, base[i]) for i, field in enumerate(fields))
        if tag == "und" or merged != base:
            resolved[tag] = merged
    return resolved


def extract_icu_list_patterns(
    icu: IcuResources,
    overrides: dict[str, str],
) -> dict[str, dict[int, tuple[str, str, str, str]]]:
    """Extracts parent-deduplicated standard and unit list patterns for all ICU locales."""
    locales = ["root", *icu.installed_locales(None)]
    raw_by_tag: dict[str, dict[int, dict[str, str]]] = {}
    slots = ["2", "start", "middle", "end"]
    for icu_name in locales:
        handle = icu.open_direct(None, icu_name)
        if not handle:
            continue
        section = icu.get_key(handle, "listPattern")
        if section:
            styles: dict[int, dict[str, str]] = {}
            for style_id, style_key in LIST_STYLE_KEYS:
                sub = icu.get_key(section, style_key)
                if not sub:
                    continue
                values = {}
                for slot in slots:
                    text = icu.read_string_child(sub, slot)
                    if text:
                        values[slot] = text
                if values:
                    styles[style_id] = values
                icu.core.ures_close_78(sub)
            if styles:
                raw_by_tag[normalize_tag(icu_name)] = styles
            icu.core.ures_close_78(section)
        icu.core.ures_close_78(handle)

    resolved_full: dict[str, dict[int, tuple[str, str, str, str]]] = {}
    deduped: dict[str, dict[int, tuple[str, str, str, str]]] = {}
    default_quad = ("{0}, {1}", "{0}, {1}", "{0}, {1}", "{0}, {1}")
    ordered_tags = sorted(raw_by_tag, key=lambda item: (0 if item == "und" else item.count("-") + 1, item))
    for tag in ordered_tags:
        parent = nearest_available_parent(tag, set(resolved_full), overrides)
        parent_styles = resolved_full.get(parent, {})
        current_raw = raw_by_tag[tag]
        current_full: dict[int, tuple[str, str, str, str]] = {}
        changed: dict[int, tuple[str, str, str, str]] = {}
        # ICU listPattern inheritance: standard -> unit-short -> {unit, unit-narrow}.
        for style_id in (0, 2, 1, 3):
            partial = current_raw.get(style_id, {})
            if style_id == 0:
                base_quad = parent_styles.get(0, default_quad)
            elif style_id == 2:
                if style_id in current_raw:
                    base_quad = current_full[0]
                elif parent and parent != "und" and 2 in parent_styles and parent_styles[2] != parent_styles.get(0):
                    base_quad = parent_styles[2]
                else:
                    base_quad = current_full[0]
            else:
                if style_id in current_raw:
                    base_quad = current_full[2]
                elif (
                    parent
                    and parent != "und"
                    and style_id in parent_styles
                    and parent_styles[style_id] != parent_styles.get(2)
                ):
                    base_quad = parent_styles[style_id]
                else:
                    base_quad = current_full[2]
            quad = tuple(partial.get(slot, base_quad[i]) for i, slot in enumerate(slots))
            current_full[style_id] = quad
            if tag == "und" or parent_styles.get(style_id) != quad:
                changed[style_id] = quad
        resolved_full[tag] = current_full
        if changed:
            deduped[tag] = changed
    return deduped


def extract_icu_duration_units(
    icu: IcuResources,
    overrides: dict[str, str],
) -> dict[str, dict[int, dict[int, str]]]:
    """Extracts parent-deduplicated pluralized duration unit templates from `icudt78l-unit`."""
    package = b"icudt78l-unit"
    locales = ["root", *icu.installed_locales(package)]
    raw_by_tag: dict[str, dict[int, dict[int, str]]] = {}
    for icu_name in locales:
        handle = icu.open_direct(package, icu_name)
        if not handle:
            continue
        slots: dict[int, dict[int, str]] = {}
        for width_id, width_key in UNIT_WIDTH_KEYS:
            units_group = icu.get_key(handle, width_key)
            if not units_group:
                continue
            duration = icu.get_key(units_group, "duration")
            if duration:
                for unit_index, unit_name in enumerate(DURATION_UNIT_NAMES):
                    unit_table = icu.get_key(duration, unit_name)
                    if not unit_table:
                        continue
                    plurals: dict[int, str] = {}
                    count = icu.core.ures_getSize_78(unit_table)
                    for i in range(count):
                        status = ctypes.c_int(0)
                        child = icu.core.ures_getByIndex_78(unit_table, i, None, ctypes.byref(status))
                        if not child:
                            continue
                        raw_key = icu.core.ures_getKey_78(child)
                        if raw_key:
                            category = raw_key.decode("ascii")
                            if category in PLURAL_CATEGORIES:
                                text = icu.read_string(child)
                                if text:
                                    plurals[PLURAL_CATEGORIES[category]] = text
                        icu.core.ures_close_78(child)
                    if plurals:
                        slots[unit_index * 3 + width_id] = plurals
                    icu.core.ures_close_78(unit_table)
                icu.core.ures_close_78(duration)
            icu.core.ures_close_78(units_group)
        if slots:
            raw_by_tag[normalize_tag(icu_name)] = slots
        icu.core.ures_close_78(handle)

    resolved_full: dict[str, dict[int, dict[int, str]]] = {}
    deduped: dict[str, dict[int, dict[int, str]]] = {}
    ordered_tags = sorted(raw_by_tag, key=lambda item: (0 if item == "und" else item.count("-") + 1, item))
    for tag in ordered_tags:
        parent = nearest_available_parent(tag, set(resolved_full), overrides)
        parent_slots = resolved_full.get(parent, {})
        current_raw = raw_by_tag[tag]
        merged_slots = {slot: dict(entries) for slot, entries in parent_slots.items()}
        # Apply ICU lateral unit fallback on base languages (parent == "und"): unitsShort -> units/unitsNarrow.
        for unit_index in range(len(DURATION_UNIT_NAMES)):
            short_slot = unit_index * 3 + 1
            long_slot = unit_index * 3
            narrow_slot = unit_index * 3 + 2
            short_raw = current_raw.get(short_slot, {})
            if short_raw:
                merged_slots.setdefault(short_slot, {}).update(short_raw)
            for target_slot in (long_slot, narrow_slot):
                target_raw = current_raw.get(target_slot, {})
                if target_raw:
                    merged_slots.setdefault(target_slot, {}).update(target_raw)
                elif short_raw and parent == "und":
                    merged_slots.setdefault(target_slot, {}).update(short_raw)
        changed_slots: dict[int, dict[int, str]] = {}
        for slot, slot_merged in merged_slots.items():
            base_entries = parent_slots.get(slot, {})
            slot_diff = {cat: tmpl for cat, tmpl in slot_merged.items() if base_entries.get(cat) != tmpl}
            if slot_diff:
                changed_slots[slot] = slot_diff
        resolved_full[tag] = merged_slots
        if changed_slots:
            deduped[tag] = changed_slots
    return deduped


def extract_icu_rbnf(
    icu: IcuResources,
) -> dict[str, tuple[list[tuple[str, list[str]]], list[tuple[str, list[str]]]]]:
    """Extracts SpelloutRules and OrdinalRules for all locales in `icudt78l-rbnf`."""
    package = b"icudt78l-rbnf"
    locales = ["root", *icu.installed_locales(package)]
    result: dict[str, tuple[list[tuple[str, list[str]]], list[tuple[str, list[str]]]]] = {}
    for icu_name in locales:
        handle = icu.open_direct(package, icu_name)
        if not handle:
            continue
        rbnf_root = icu.get_key(handle, "RBNFRules")
        if rbnf_root:
            spellout = _read_rbnf_category(icu, rbnf_root, "SpelloutRules")
            ordinal = _read_rbnf_category(icu, rbnf_root, "OrdinalRules")
            if spellout or ordinal:
                result[normalize_tag(icu_name)] = (spellout, ordinal)
            icu.core.ures_close_78(rbnf_root)
        icu.core.ures_close_78(handle)
    return result


def _read_rbnf_category(
    icu: IcuResources,
    rbnf_root: ctypes.c_void_p,
    category: str,
) -> list[tuple[str, list[str]]]:
    group = icu.get_key(rbnf_root, category)
    if not group:
        return []
    sets: list[tuple[str, list[str]]] = []
    current_name: str | None = None
    current_rules: list[str] = []
    count = icu.core.ures_getSize_78(group)
    for i in range(count):
        status = ctypes.c_int(0)
        child = icu.core.ures_getByIndex_78(group, i, None, ctypes.byref(status))
        if not child:
            continue
        line = icu.read_string(child)
        icu.core.ures_close_78(child)
        if not line:
            continue
        if line.startswith("%") and line.endswith(":"):
            if current_name is not None:
                sets.append((current_name, current_rules))
            current_name = line[:-1]
            current_rules = []
        elif current_name is not None:
            current_rules.append(line)
    if current_name is not None:
        sets.append((current_name, current_rules))
    icu.core.ures_close_78(group)
    return sets


def extract_icu_extra_calendars(icu: IcuResources) -> dict[str, dict[int, dict]]:
    """Extracts month and era names for Indian, Coptic, Ethiopic, and Dangi from ICU 78."""
    locales = ["root", *icu.installed_locales(None)]
    extracted: dict[str, dict[int, dict]] = {}
    for icu_name in locales:
        handle = icu.open_direct(None, icu_name)
        if not handle:
            continue
        calendars = icu.get_key(handle, "calendar")
        if calendars:
            tag = normalize_tag(icu_name)
            for cal_id, cal_name in EXTRA_CALENDARS:
                cal_handle = icu.get_key(calendars, cal_name)
                if not cal_handle:
                    continue
                cal_dict = _extract_icu_calendar_symbols(icu, cal_handle)
                if cal_dict:
                    extracted.setdefault(tag, {})[cal_id] = cal_dict
                icu.core.ures_close_78(cal_handle)
            icu.core.ures_close_78(calendars)
        icu.core.ures_close_78(handle)
    return extracted


def _extract_icu_calendar_symbols(icu: IcuResources, cal_handle: ctypes.c_void_p) -> dict:
    result: dict = {}
    month_names = icu.get_key(cal_handle, "monthNames")
    if month_names:
        months: dict[int, dict[int, str]] = {}
        for context_offset, context in enumerate(["format", "stand-alone"]):
            context_handle = icu.get_key(month_names, context)
            if not context_handle:
                continue
            for width_offset, width in enumerate(["wide", "abbreviated", "narrow"]):
                width_handle = icu.get_key(context_handle, width)
                if not width_handle:
                    continue
                entries: dict[int, str] = {}
                count = icu.core.ures_getSize_78(width_handle)
                for i in range(count):
                    status = ctypes.c_int(0)
                    child = icu.core.ures_getByIndex_78(width_handle, i, None, ctypes.byref(status))
                    if child:
                        text = icu.read_string(child)
                        if text:
                            entries[i + 1] = text
                        icu.core.ures_close_78(child)
                if entries:
                    months[context_offset * 3 + width_offset] = entries
                icu.core.ures_close_78(width_handle)
            icu.core.ures_close_78(context_handle)
        if months:
            result["months"] = months
        icu.core.ures_close_78(month_names)

    eras_handle = icu.get_key(cal_handle, "eras")
    if eras_handle:
        eras: dict[int, dict[int, str]] = {}
        for width_offset, width_key in enumerate(["abbreviated", "wide", "narrow"]):
            width_handle = icu.get_key(eras_handle, width_key)
            if not width_handle:
                continue
            entries = {}
            count = icu.core.ures_getSize_78(width_handle)
            for i in range(count):
                status = ctypes.c_int(0)
                child = icu.core.ures_getByIndex_78(width_handle, i, None, ctypes.byref(status))
                if child:
                    text = icu.read_string(child)
                    if text:
                        entries[i] = text
                    icu.core.ures_close_78(child)
            if entries:
                eras[width_offset] = entries
            icu.core.ures_close_78(width_handle)
        if eras:
            result["eras"] = eras
        icu.core.ures_close_78(eras_handle)
    return result


def extract_metazone_offsets(
    cldr_root: Path,
    tzdata_root: Path = Path("/usr/share/zoneinfo"),
) -> tuple[dict[str, tuple[int, int]], dict[str, str], dict[str, str], dict[str, str]]:
    """Extracts `(standard, daylight)` offsets, zone territories, golden zones, and IANA links."""
    meta_json = json.loads((cldr_root / "cldr-core/supplemental/metaZones.json").read_text(encoding="utf-8"))
    metazones_list = meta_json["supplemental"]["metaZones"]["metazones"]
    golden: dict[str, str] = {}
    zone_territories: dict[str, str] = {}
    for item in metazones_list:
        entry = item.get("mapZone")
        if not isinstance(entry, dict):
            continue
        territory = entry.get("_territory", "")
        zone_id = entry.get("_type", "")
        metazone = entry.get("_other", "")
        if territory == "001" and metazone and zone_id:
            golden[metazone] = zone_id
        elif len(territory) == 2 and zone_id:
            zone_territories[zone_id] = territory

    zone_tab_path = tzdata_root / ZONE_TAB_NAME
    if not zone_tab_path.is_file():
        raise RuntimeError(f"Missing required IANA zone territory table: {zone_tab_path}")
    for line in zone_tab_path.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        columns = line.split("\t")
        if len(columns) >= 3:
            primary_country = columns[0].split(",")[0].strip()
            zone_id = columns[2].strip()
            if len(primary_country) == 2 and zone_id:
                zone_territories.setdefault(zone_id, primary_country)

    zone_links: dict[str, str] = {}
    tzdata_zi = tzdata_root / "tzdata.zi"
    if tzdata_zi.is_file():
        for line in tzdata_zi.read_text(encoding="utf-8").splitlines():
            if not line.startswith("L "):
                continue
            parts = line.split()
            if len(parts) >= 3:
                target_zone, alias_zone = parts[1], parts[2]
                zone_links[alias_zone] = target_zone
                if target_zone in zone_territories and alias_zone not in zone_territories:
                    zone_territories[alias_zone] = zone_territories[target_zone]
                elif alias_zone in zone_territories and target_zone not in zone_territories:
                    zone_territories[target_zone] = zone_territories[alias_zone]

    offsets: dict[str, tuple[int, int]] = {}
    for metazone, zone_id in sorted(golden.items()):
        zone_file = tzdata_root / zone_id
        if not zone_file.is_file():
            raise RuntimeError(f"Missing IANA tzdata file for golden zone {zone_id!r}: {zone_file}")
        with zone_file.open("rb") as handle:
            zone = ZoneInfo.from_file(handle, key=zone_id)
        winter = datetime(2024, 1, 15, 12, 0, tzinfo=zone)
        summer = datetime(2024, 7, 15, 12, 0, tzinfo=zone)
        winter_offset = int(winter.utcoffset().total_seconds())
        summer_offset = int(summer.utcoffset().total_seconds())
        winter_daylight = int(winter.dst().total_seconds()) if winter.dst() else 0
        summer_daylight = int(summer.dst().total_seconds()) if summer.dst() else 0
        if winter_daylight == 0 and summer_daylight != 0:
            standard_offset, daylight_offset = winter_offset, summer_offset
        elif summer_daylight == 0 and winter_daylight != 0:
            standard_offset, daylight_offset = summer_offset, winter_offset
        else:
            standard_offset = min(winter_offset, summer_offset)
            daylight_offset = (
                max(winter_offset, summer_offset) if winter_offset != summer_offset else standard_offset + 3600
            )
        offsets[metazone] = (standard_offset, daylight_offset)
    return offsets, zone_territories, golden, zone_links


def extract_umm_al_qura_table(icu: IcuResources) -> tuple[int, int, list[int]]:
    """Extracts the ICU 78 Umm al-Qura month-length table for 1300..=1600 AH (Unicode-3.0)."""
    utc_utf16 = "UTC".encode("utf-16-le")
    status = ctypes.c_int(0)
    calendar = icu.i18n.ucal_open_78(utc_utf16, 3, b"ar_SA@calendar=islamic-umalqura", 0, ctypes.byref(status))

    def day_number(year: int, month: int, day: int) -> int:
        icu.i18n.ucal_clear_78(calendar)
        icu.i18n.ucal_setDate_78(calendar, year, month - 1, day, ctypes.byref(status))
        millis = icu.i18n.ucal_getMillis_78(calendar, ctypes.byref(status))
        return round(millis / 86_400_000.0)

    start_year = 1300
    end_year = 1600
    epoch_days = day_number(start_year, 1, 1)
    cursor = epoch_days
    masks: list[int] = []
    for year in range(start_year, end_year + 1):
        mask = 0
        for month in range(1, 13):
            next_year = year + (1 if month == 12 else 0)
            next_month = 1 if month == 12 else month + 1
            next_day = day_number(next_year, next_month, 1)
            if next_day - cursor == 30:
                mask |= 1 << (month - 1)
            cursor = next_day
        masks.append(mask)
    icu.i18n.ucal_close_78(calendar)
    return epoch_days, start_year, masks
