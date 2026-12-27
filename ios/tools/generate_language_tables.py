#!/usr/bin/env python3
"""Generates compact compressed CLDR 46 + ICU 78 tables for Game Bridge's iPhone layer.

Verifies the pinned CLDR 46.0.0 JSON tree, ICU 78.3 shared libraries, and IANA tzdata 2026f
files, then writes seven binary tables into `ios/src/apple/core_data/language_data/`.

Uses `language_table_store`, `language_calendar_tables`, `language_number_tables`,
`language_name_tables`, and `icu_language_extractors`.

Main parts, in order: `main`, which verifies pinned inputs, runs all seven builders, and
reports compressed table sizes.
"""

import sys

from icu_language_extractors import IcuResources
from language_calendar_tables import build_dates, build_supplemental
from language_name_tables import build_names, build_timezones
from language_number_tables import build_currencies, build_numbers, build_rbnf
from language_table_store import (
    CLDR_ROOT,
    EXPECTED_CLDR_VERSION,
    EXPECTED_ICU_VERSION,
    OUTPUT_FOLDER,
    TZDATA_ROOT,
    read_json,
    verify_cldr_sources,
    verify_tzdata_sources,
)


def main() -> int:
    """Verifies pinned inputs, runs all builders, and reports compressed table sizes."""
    verify_cldr_sources(CLDR_ROOT)
    tzdata_version = verify_tzdata_sources(TZDATA_ROOT)
    icu = IcuResources(expected_version=EXPECTED_ICU_VERSION)
    print(
        f"Verified sources: CLDR {EXPECTED_CLDR_VERSION}, "
        f"ICU {'.'.join(str(part) for part in EXPECTED_ICU_VERSION[:2])}, tzdata {tzdata_version}"
    )

    OUTPUT_FOLDER.mkdir(parents=True, exist_ok=True)
    overrides = read_json("cldr-core/supplemental/parentLocales.json")["supplemental"]["parentLocales"]["parentLocale"]

    supplemental_bytes, active_currencies = build_supplemental(icu, overrides, TZDATA_ROOT)
    totals = [("supplemental.bin", len(supplemental_bytes), 0)]
    for label, builder in [
        ("dates.bin", lambda: build_dates(icu, overrides)),
        ("numbers.bin", lambda: build_numbers(overrides)),
        ("currencies.bin", lambda: build_currencies(overrides, active_currencies)),
        ("names.bin", lambda: build_names(overrides)),
        ("timezones.bin", lambda: build_timezones(overrides)),
        ("rbnf.bin", lambda: build_rbnf(icu)),
    ]:
        packed_size, raw_size = builder()
        totals.append((label, packed_size, raw_size))

    grand_total = sum(packed for _, packed, _ in totals)
    for label, packed, raw in totals:
        print(f"{label:18s}  {packed / 1024:7.1f} KB  (raw {raw / 1024:7.1f} KB)")
    print(f"{'TOTAL':18s}  {grand_total / 1024:7.1f} KB  ({grand_total / (1024 * 1024):.2f} MB)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
