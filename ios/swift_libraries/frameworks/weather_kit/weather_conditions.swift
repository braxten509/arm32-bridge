// The weather of a moment, an hour, a minute and a day, as values a program can keep and read back.
//
// Used by programs that import WeatherKit. No forecast is ever fetched here.
// Uses the kinds of `weather_kinds.swift`.
//
// Main parts, in order: now, the hour, the minute, the day and its halves, wind, sun and moon.

import CoreLocation
import Foundation

public struct WeatherMetadata {
    public var date: Date
    public var expirationDate: Date
    private var latitude: Double
    private var longitude: Double

    public var location: CLLocation {
        get { return CLLocation(latitude: latitude, longitude: longitude) }
        set { (latitude, longitude) = (newValue.coordinate.latitude, newValue.coordinate.longitude) }
    }
}

extension WeatherMetadata: Equatable {}
extension WeatherMetadata: Codable {}
extension WeatherMetadata: Sendable {}

public struct CurrentWeather {
    public var date: Date
    public var cloudCover: Double
    public var cloudCoverByAltitude: CloudCoverByAltitude
    public var condition: WeatherCondition
    public var symbolName: String
    public var dewPoint: Measurement<UnitTemperature>
    public var humidity: Double
    public var precipitationIntensity: Measurement<UnitSpeed>
    public var pressure: Measurement<UnitPressure>
    public var pressureTrend: PressureTrend
    public var isDaylight: Bool
    public var temperature: Measurement<UnitTemperature>
    public var apparentTemperature: Measurement<UnitTemperature>
    public var uvIndex: UVIndex
    public var visibility: Measurement<UnitLength>
    public var wind: Wind
    public var metadata: WeatherMetadata
}

extension CurrentWeather: Equatable {}
extension CurrentWeather: Codable {}
extension CurrentWeather: Sendable {}

public struct HourWeather {
    public var date: Date
    public var cloudCover: Double
    public var cloudCoverByAltitude: CloudCoverByAltitude
    public var condition: WeatherCondition
    public var symbolName: String
    public var dewPoint: Measurement<UnitTemperature>
    public var humidity: Double
    public var isDaylight: Bool
    public var precipitation: Precipitation
    public var precipitationChance: Double
    public var precipitationAmount: Measurement<UnitLength>
    public var snowfallAmount: Measurement<UnitLength>
    public var pressure: Measurement<UnitPressure>
    public var pressureTrend: PressureTrend
    public var temperature: Measurement<UnitTemperature>
    public var apparentTemperature: Measurement<UnitTemperature>
    public var uvIndex: UVIndex
    public var visibility: Measurement<UnitLength>
    public var wind: Wind
}

extension HourWeather: Equatable {}
extension HourWeather: Codable {}
extension HourWeather: Sendable {}

public struct MinuteWeather {
    public var date: Date
    public var precipitation: Precipitation
    public var precipitationChance: Double
    public var precipitationIntensity: Measurement<UnitSpeed>
}

extension MinuteWeather: Equatable {}
extension MinuteWeather: Codable {}
extension MinuteWeather: Sendable {}

public struct DayWeather {
    public var date: Date
    public var condition: WeatherCondition
    public var symbolName: String
    public var highTemperature: Measurement<UnitTemperature>
    public var highTemperatureTime: Date?
    public var lowTemperature: Measurement<UnitTemperature>
    public var lowTemperatureTime: Date?
    public var maximumHumidity: Double
    public var minimumHumidity: Double
    public var precipitation: Precipitation
    public var precipitationChance: Double
    @backDeployed(before: iOS 16.4)
    public var precipitationAmount: Measurement<UnitLength> { return rainfallAmount }
    public var rainfallAmount: Measurement<UnitLength>
    public var snowfallAmount: Measurement<UnitLength>
    public var precipitationAmountByType: PrecipitationAmountByType
    public var sun: SunEvents
    public var moon: MoonEvents
    public var uvIndex: UVIndex
    public var maximumVisibility: Double
    public var minimumVisibility: Double
    public var wind: Wind
    public var highWindSpeed: Measurement<UnitSpeed>?
    public var daytimeForecast: DayPartForecast
    public var overnightForecast: DayPartForecast
    public var restOfDayForecast: DayPartForecast?
}

extension DayWeather: Equatable {}
extension DayWeather: Codable {}
extension DayWeather: Sendable {}

public struct DayPartForecast {
    public var cloudCover: Double
    public var cloudCoverByAltitude: CloudCoverByAltitude
    public var condition: WeatherCondition
    public var highTemperature: Measurement<UnitTemperature>
    public var lowTemperature: Measurement<UnitTemperature>
    public var precipitation: Precipitation
    public var precipitationAmountByType: PrecipitationAmountByType
    public var precipitationChance: Double
    public var maximumHumidity: Double
    public var minimumHumidity: Double
    public var maximumVisibility: Measurement<UnitLength>
    public var minimumVisibility: Measurement<UnitLength>
    public var wind: Wind
    public var highWindSpeed: Measurement<UnitSpeed>
}

// A day holds its halves, so they are compared and written as it is.
extension DayPartForecast: Equatable {}
extension DayPartForecast: Codable {}
extension DayPartForecast: Sendable {}

public struct CloudCoverByAltitude {
    public var low: Double
    public var medium: Double
    public var high: Double
}

extension CloudCoverByAltitude: Equatable {}
extension CloudCoverByAltitude: Codable {}
extension CloudCoverByAltitude: Sendable {}

public struct PrecipitationAmountByType: Codable, Equatable {
    public var hail: Measurement<UnitLength>
    public var mixed: Measurement<UnitLength>
    public var rainfall: Measurement<UnitLength>
    public var sleet: Measurement<UnitLength>
    public var precipitation: Measurement<UnitLength>
    public var snowfallAmount: SnowfallAmount
}

extension PrecipitationAmountByType: Sendable {}

public struct SnowfallAmount: Codable, Equatable {
    public var amount: Measurement<UnitLength>
    public var maximum: Measurement<UnitLength>
    public var minimum: Measurement<UnitLength>
    public var amountLiquidEquivalent: Measurement<UnitLength>
    public var maximumLiquidEquivalent: Measurement<UnitLength>
    public var minimumLiquidEquivalent: Measurement<UnitLength>
}

extension SnowfallAmount: Sendable {}

public struct Wind {
    public var compassDirection: Wind.CompassDirection
    public var direction: Measurement<UnitAngle>
    public var speed: Measurement<UnitSpeed>
    public var gust: Measurement<UnitSpeed>?

    @frozen public enum CompassDirection: String, Codable, CaseIterable, CustomStringConvertible {
        case north
        case northNortheast
        case northeast
        case eastNortheast
        case east
        case eastSoutheast
        case southeast
        case southSoutheast
        case south
        case southSouthwest
        case southwest
        case westSouthwest
        case west
        case westNorthwest
        case northwest
        case northNorthwest

        public var abbreviation: String {
            let short = [
                "N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW", "NW", "NNW",
            ]
            return short[CompassDirection.allCases.firstIndex(of: self) ?? 0]
        }

        public var description: String { return spoken(rawValue) }
        public var accessibilityDescription: String { return spoken(rawValue) }
    }
}

extension Wind: Equatable {}
extension Wind: Codable {}
extension Wind: Sendable {}

public struct UVIndex {
    public var value: Int
    public var category: UVIndex.ExposureCategory

    @frozen public enum ExposureCategory: String, Codable, Comparable, CustomStringConvertible, CaseIterable {
        case low
        case moderate
        case high
        case veryHigh
        case extreme

        public var rangeValue: ClosedRange<Int> {
            switch self {
            case .low: return 0...2
            case .moderate: return 3...5
            case .high: return 6...7
            case .veryHigh: return 8...10
            case .extreme: return 11...Int.max
            }
        }

        public var description: String { return spoken(rawValue) }
        public var accessibilityDescription: String { return description.lowercased() }

        public static func < (lhs: UVIndex.ExposureCategory, rhs: UVIndex.ExposureCategory) -> Bool {
            return lhs.rangeValue.lowerBound < rhs.rangeValue.lowerBound
        }
    }
}

extension UVIndex: Equatable {}
extension UVIndex: Codable {}
extension UVIndex: Sendable {}

public struct SunEvents {
    public var astronomicalDawn: Date?
    public var nauticalDawn: Date?
    public var civilDawn: Date?
    public var sunrise: Date?
    public var solarNoon: Date?
    public var sunset: Date?
    public var civilDusk: Date?
    public var nauticalDusk: Date?
    public var astronomicalDusk: Date?
    public var solarMidnight: Date?
}

extension SunEvents: Equatable {}
extension SunEvents: Codable {}
extension SunEvents: Sendable {}

public struct MoonEvents {
    public var phase: MoonPhase
    public var moonrise: Date?
    public var moonset: Date?
}

extension MoonEvents: Equatable {}
extension MoonEvents: Codable {}
extension MoonEvents: Sendable {}
