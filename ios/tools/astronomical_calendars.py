#!/usr/bin/env python3
"""Astronomical Meeus Chinese/Dangi calendar table builder for Game Bridge.

Used by `ios/tools/generate_language_tables.py` to generate compact 1900..=2100 lunisolar year
tables (Chinese at UTC+8 Beijing meridian and Dangi at UTC+9 Seoul meridian) from Jean Meeus
"Astronomical Algorithms" Chapters 25 and 49.

Main parts, in order: public `compute_lunisolar_table` builder and private Meeus Delta-T,
new moon, solar longitude, and solar term solvers.
"""

import math
from datetime import UTC, datetime


def compute_lunisolar_table(
    start_year: int = 1900,
    end_year: int = 2100,
    utc_offset_hours: float = 8.0,
) -> list[tuple[int, int, int]]:
    """Computes Chinese/Dangi year tables (1900..=2100) from Jean Meeus Ch. 25 & Ch. 49."""
    winter_solstice = {
        year: _jde_to_local_day(_solar_term_jde(year, 270.0), utc_offset_hours)
        for year in range(start_year - 2, end_year + 3)
    }
    new_moons = sorted(
        {_jde_to_local_day(_new_moon_jde(lunation), utc_offset_hours) for lunation in range(-1270, 1290)}
    )
    major_terms = {
        _jde_to_local_day(_solar_term_jde(year, float(degree)), utc_offset_hours)
        for year in range(start_year - 2, end_year + 3)
        for degree in range(0, 360, 30)
    }

    labeled_months: list[tuple[int, bool, int, int]] = []
    for year in range(start_year - 1, end_year + 2):
        index_start = max(i for i, day in enumerate(new_moons) if day <= winter_solstice[year - 1])
        index_end = max(i for i, day in enumerate(new_moons) if day <= winter_solstice[year])
        sui_moons = new_moons[index_start:index_end]
        leap_index = None
        if len(sui_moons) == 13:
            for offset in range(1, len(sui_moons)):
                month_start = sui_moons[offset]
                month_end = new_moons[index_start + offset + 1]
                if not any(month_start <= term < month_end for term in major_terms):
                    leap_index = offset
                    break
        month_number = 11
        for offset, month_start in enumerate(sui_moons):
            length = new_moons[index_start + offset + 1] - month_start
            if offset == leap_index:
                labeled_months.append((month_number, True, month_start, length))
            else:
                if offset > 0:
                    month_number = (month_number % 12) + 1
                labeled_months.append((month_number, False, month_start, length))

    years: dict[int, list[tuple[int, bool, int, int]]] = {}
    current_year: int | None = None
    buffer: list[tuple[int, bool, int, int]] = []
    for month_number, is_leap, month_start, length in labeled_months:
        if month_number == 1 and not is_leap:
            if current_year is not None:
                years[current_year] = buffer
            current_year = datetime.fromtimestamp(month_start * 86_400, tz=UTC).year
            buffer = [(month_number, is_leap, month_start, length)]
        elif current_year is not None:
            buffer.append((month_number, is_leap, month_start, length))

    entries: list[tuple[int, int, int]] = []
    for year in range(start_year, end_year + 1):
        months = years[year]
        new_year_day = months[0][2]
        mask = 0
        leap_month = 0
        for i, (month_number, is_leap, _, length) in enumerate(months):
            if length == 30:
                mask |= 1 << i
            if is_leap:
                leap_month = month_number
        entries.append((new_year_day, mask, leap_month))
    return entries


def _jde_to_local_day(julian_ephemeris_day: float, utc_offset_hours: float) -> int:
    year = 2000.0 + (julian_ephemeris_day - 2451545.0) / 365.25
    if year < 1920.0:
        shifted = year - 1900.0
        ephemeris_delta = (
            -2.79 + 1.494119 * shifted - 0.0598939 * shifted**2 + 0.0061966 * shifted**3 - 0.000197 * shifted**4
        )
    elif year < 1941.0:
        shifted = year - 1920.0
        ephemeris_delta = 21.20 + 0.84493 * shifted - 0.076100 * shifted**2 + 0.0020936 * shifted**3
    elif year < 1961.0:
        shifted = year - 1950.0
        ephemeris_delta = 29.07 + 0.407 * shifted - shifted**2 / 233.0 + shifted**3 / 2547.0
    elif year < 1986.0:
        shifted = year - 1975.0
        ephemeris_delta = 45.45 + 1.067 * shifted - shifted**2 / 260.0 - shifted**3 / 718.0
    elif year < 2005.0:
        shifted = year - 2000.0
        ephemeris_delta = (
            63.86
            + 0.3345 * shifted
            - 0.060374 * shifted**2
            + 0.0017275 * shifted**3
            + 0.000651814 * shifted**4
            + 0.00002373599 * shifted**5
        )
    elif year < 2050.0:
        shifted = year - 2000.0
        ephemeris_delta = 62.92 + 0.32217 * shifted + 0.005589 * shifted**2
    else:
        centuries = (year - 1820.0) / 100.0
        ephemeris_delta = -20.0 + 32.0 * centuries**2 - 0.5628 * (2150.0 - year)
    julian_ut = julian_ephemeris_day - ephemeris_delta / 86_400.0
    return math.floor(julian_ut + 0.5 + utc_offset_hours / 24.0) - 2440588


def _new_moon_jde(lunation: int) -> float:
    centuries = lunation / 1236.85
    centuries_squared = centuries * centuries
    centuries_cubed = centuries_squared * centuries
    centuries_fourth = centuries_cubed * centuries
    base = (
        2451550.09766
        + 29.530588861 * lunation
        + 0.00015437 * centuries_squared
        - 0.000000150 * centuries_cubed
        + 0.00000000073 * centuries_fourth
    )
    eccentricity = 1.0 - 0.002516 * centuries - 0.0000074 * centuries_squared
    sun_anomaly = math.radians(
        (2.5534 + 29.10535670 * lunation - 0.0000014 * centuries_squared - 0.00000011 * centuries_cubed) % 360.0
    )
    moon_anomaly = math.radians(
        (
            201.5643
            + 385.81693528 * lunation
            + 0.0107582 * centuries_squared
            + 0.00001238 * centuries_cubed
            - 0.000000058 * centuries_fourth
        )
        % 360.0
    )
    latitude_arg = math.radians(
        (
            160.7108
            + 390.67050284 * lunation
            - 0.0016118 * centuries_squared
            - 0.00000227 * centuries_cubed
            + 0.000000011 * centuries_fourth
        )
        % 360.0
    )
    node_long = math.radians(
        (124.7746 - 1.56375588 * lunation + 0.0020672 * centuries_squared + 0.00000215 * centuries_cubed) % 360.0
    )
    periodic = (
        -0.40720 * math.sin(moon_anomaly)
        + 0.17241 * eccentricity * math.sin(sun_anomaly)
        + 0.01608 * math.sin(2.0 * moon_anomaly)
        + 0.01039 * math.sin(2.0 * latitude_arg)
        + 0.00739 * eccentricity * math.sin(moon_anomaly - sun_anomaly)
        - 0.00514 * eccentricity * math.sin(moon_anomaly + sun_anomaly)
        + 0.00208 * eccentricity * eccentricity * math.sin(2.0 * sun_anomaly)
        - 0.00111 * math.sin(moon_anomaly - 2.0 * latitude_arg)
        - 0.00057 * math.sin(moon_anomaly + 2.0 * latitude_arg)
        + 0.00056 * eccentricity * math.sin(2.0 * moon_anomaly + sun_anomaly)
        - 0.00042 * math.sin(3.0 * moon_anomaly)
        + 0.00042 * eccentricity * math.sin(sun_anomaly + 2.0 * latitude_arg)
        + 0.00038 * eccentricity * math.sin(sun_anomaly - 2.0 * latitude_arg)
        - 0.00024 * eccentricity * math.sin(2.0 * moon_anomaly - sun_anomaly)
        - 0.00017 * math.sin(node_long)
        - 0.00007 * math.sin(moon_anomaly + 2.0 * sun_anomaly)
        + 0.00004 * math.sin(2.0 * moon_anomaly - 2.0 * latitude_arg)
        + 0.00004 * math.sin(3.0 * sun_anomaly)
        + 0.00003 * math.sin(moon_anomaly + sun_anomaly - 2.0 * latitude_arg)
        + 0.00003 * math.sin(2.0 * moon_anomaly + 2.0 * latitude_arg)
        - 0.00003 * math.sin(moon_anomaly + sun_anomaly + 2.0 * latitude_arg)
        + 0.00003 * math.sin(moon_anomaly - sun_anomaly + 2.0 * latitude_arg)
        - 0.00002 * math.sin(moon_anomaly - sun_anomaly - 2.0 * latitude_arg)
        - 0.00002 * math.sin(3.0 * moon_anomaly + sun_anomaly)
        + 0.00002 * math.sin(4.0 * moon_anomaly)
    )
    planetary_terms = [
        (299.77 + 0.107408 * lunation - 0.009173 * centuries_squared, 0.000325),
        (251.88 + 0.016321 * lunation, 0.000165),
        (251.83 + 26.651886 * lunation, 0.000164),
        (349.42 + 36.412478 * lunation, 0.000126),
        (84.66 + 18.206239 * lunation, 0.000110),
        (141.74 + 53.303771 * lunation, 0.000062),
        (207.14 + 2.453732 * lunation, 0.000060),
        (154.84 + 7.306860 * lunation, 0.000056),
        (34.52 + 27.261239 * lunation, 0.000047),
        (207.19 + 0.121824 * lunation, 0.000042),
        (291.34 + 1.844379 * lunation, 0.000040),
        (161.72 + 24.198154 * lunation, 0.000037),
        (239.56 + 25.513099 * lunation, 0.000035),
        (331.55 + 3.592518 * lunation, 0.000023),
    ]
    planetary = sum(coeff * math.sin(math.radians(angle % 360.0)) for angle, coeff in planetary_terms)
    return base + periodic + planetary


def _solar_longitude(julian_ephemeris_day: float) -> float:
    centuries = (julian_ephemeris_day - 2451545.0) / 36525.0
    mean_long = (280.46646 + 36000.76983 * centuries + 0.0003032 * centuries * centuries) % 360.0
    anomaly = math.radians((357.52911 + 35999.05029 * centuries - 0.0001537 * centuries * centuries) % 360.0)
    center = (
        (1.914602 - 0.004817 * centuries - 0.000014 * centuries * centuries) * math.sin(anomaly)
        + (0.019993 - 0.000101 * centuries) * math.sin(2.0 * anomaly)
        + 0.000289 * math.sin(3.0 * anomaly)
    )
    omega = math.radians((125.04 - 1934.136 * centuries) % 360.0)
    return (mean_long + center - 0.00569 - 0.00478 * math.sin(omega)) % 360.0


def _solar_term_jde(year: int, target_degrees: float) -> float:
    equinox = 2451624.0 + 365.2422 * (year - 2000)
    shift = target_degrees - 360.0 if target_degrees >= 270.0 else target_degrees
    estimate = equinox + shift / 360.0 * 365.2422 + (365.2422 if target_degrees >= 270.0 else 0.0)
    for _ in range(8):
        diff = ((target_degrees - _solar_longitude(estimate) + 180.0) % 360.0) - 180.0
        estimate += diff / 360.0 * 365.2422
        if abs(diff) < 1e-7:
            break
    return estimate
