// WeatherKit's named kinds: conditions, precipitation, trends, severities and moon phases.
//
// Used by the values of this folder and by programs that draw their own weather.
// Uses the case's own name for its words, except where Apple's words differ.
//
// Main parts, in order: the words of a name, then each kind.

import Foundation

/// "mostlyClear" as "Mostly Clear".
func spoken(_ name: String) -> String {
    var words = ""
    for letter in name {
        if words.isEmpty {
            words += letter.uppercased()
        } else {
            if letter.isUppercase { words += " " }
            words.append(letter)
        }
    }
    return words
}

public enum WeatherCondition: String, CaseIterable, CustomStringConvertible, Hashable {
    case blizzard
    case blowingDust
    case blowingSnow
    case breezy
    case clear
    case cloudy
    case drizzle
    case flurries
    case foggy
    case freezingDrizzle
    case freezingRain
    case frigid
    case hail
    case haze
    case heavyRain
    case heavySnow
    case hot
    case hurricane
    case isolatedThunderstorms
    case mostlyClear
    case mostlyCloudy
    case partlyCloudy
    case rain
    case scatteredThunderstorms
    case sleet
    case smoky
    case snow
    case strongStorms
    case sunFlurries
    case sunShowers
    case thunderstorms
    case tropicalStorm
    case windy
    case wintryMix

    public var description: String {
        switch self {
        case .blowingDust: return "Dust"
        case .foggy: return "Fog"
        case .frigid: return "Cold"
        case .smoky: return "Smoke"
        case .strongStorms: return "Severe Thunderstorm"
        case .thunderstorms: return "Thunderstorm"
        default: return spoken(rawValue)
        }
    }
    public var accessibilityDescription: String { return description.lowercased() }
}

extension WeatherCondition: Codable {}
extension WeatherCondition: Sendable {}

public enum Precipitation: String, CaseIterable, CustomStringConvertible, Hashable {
    case none
    case hail
    case mixed
    case rain
    case sleet
    case snow

    public var description: String {
        switch self {
        case .none: return ""
        case .mixed: return "wintry mix"
        default: return rawValue
        }
    }
    public var accessibilityDescription: String { return description }
}

extension Precipitation: Codable {}
extension Precipitation: Sendable {}

public enum PressureTrend: String, CaseIterable, CustomStringConvertible, Hashable {
    case rising
    case falling
    case steady

    public var description: String { return spoken(rawValue) }
    public var accessibilityDescription: String { return rawValue }
}

extension PressureTrend: Codable {}
extension PressureTrend: Sendable {}

public enum WeatherSeverity: String, CaseIterable, CustomStringConvertible, Hashable {
    case minor
    case moderate
    case severe
    case extreme
    case unknown

    public var description: String { return rawValue }
    public var accessibilityDescription: String {
        switch self {
        case .minor: return "minor severity"
        case .moderate: return "moderate severity"
        case .severe: return "severe weather"
        case .extreme: return "extreme weather"
        case .unknown: return "unknown weather severity"
        }
    }
}

extension WeatherSeverity: Codable {}
extension WeatherSeverity: Sendable {}

public enum Deviation: Codable, Equatable, Hashable {
    case muchHigher
    case higher
    case normal
    case lower
    case muchLower
}

extension Deviation: Sendable {}

@frozen public enum MoonPhase: String, CustomStringConvertible, CaseIterable {
    case new
    case waxingCrescent
    case firstQuarter
    case waxingGibbous
    case full
    case waningGibbous
    case lastQuarter
    case waningCrescent

    public var description: String {
        switch self {
        case .new: return "New Moon"
        case .full: return "Full Moon"
        default: return spoken(rawValue)
        }
    }
    public var accessibilityDescription: String { return description.lowercased() }

    public var symbolName: String {
        switch self {
        case .new: return "moonphase.new.moon"
        case .waxingCrescent: return "moonphase.waxing.crescent"
        case .firstQuarter: return "moonphase.first.quarter"
        case .waxingGibbous: return "moonphase.waxing.gibbous"
        case .full: return "moonphase.full.moon"
        case .waningGibbous: return "moonphase.waning.gibbous"
        case .lastQuarter: return "moonphase.last.quarter"
        case .waningCrescent: return "moonphase.waning.crescent"
        }
    }
}

extension MoonPhase: Equatable {}
extension MoonPhase: Codable {}
