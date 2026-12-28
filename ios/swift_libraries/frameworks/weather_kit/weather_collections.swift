// The collections WeatherKit answers with: forecasts, statistics, summaries, alerts and changes.
//
// Used by programs that import WeatherKit.
// Uses the values of `weather_conditions.swift`.
//
// Main parts, in order: the whole weather, forecasts, statistics and summaries, comparisons and
// changes, then alerts.

import Foundation

public struct Weather {
    public var currentWeather: CurrentWeather
    public var minuteForecast: Forecast<MinuteWeather>?
    public var hourlyForecast: Forecast<HourWeather>
    public var dailyForecast: Forecast<DayWeather>
    public var weatherAlerts: [WeatherAlert]?
    public var availability: WeatherAvailability
}

extension Weather: Equatable {}
extension Weather: Codable {}
extension Weather: Sendable {}

public struct Forecast<Element>: RandomAccessCollection, Codable, Equatable
where Element: Decodable, Element: Encodable, Element: Equatable, Element: Sendable {
    public typealias Index = Int

    public var forecast: [Element]
    public var metadata: WeatherMetadata

    public var startIndex: Index { return forecast.startIndex }
    public var endIndex: Index { return forecast.endIndex }
    public subscript(position: Index) -> Element { return forecast[position] }
}

extension Forecast: Sendable {}

extension Forecast where Element == MinuteWeather {
    public var summary: String {
        let wet = forecast.first { $0.precipitation != .none }
        return wet.map { "\($0.precipitation.description) expected" } ?? "No precipitation expected"
    }
}

extension Forecast {
    public static func == (lhs: Forecast<MinuteWeather>, rhs: Forecast<MinuteWeather>) -> Bool {
        return lhs.forecast == rhs.forecast && lhs.metadata == rhs.metadata
    }
}

private enum ForecastKeys: String, CodingKey { case forecast, metadata }

extension Forecast where Element == HourWeather {
    public init(from decoder: any Decoder) throws {
        let keyed = try decoder.container(keyedBy: ForecastKeys.self)
        self.init(
            forecast: try keyed.decode([HourWeather].self, forKey: .forecast),
            metadata: try keyed.decode(WeatherMetadata.self, forKey: .metadata))
    }

    public func encode(to encoder: any Encoder) throws {
        var keyed = encoder.container(keyedBy: ForecastKeys.self)
        try keyed.encode(forecast, forKey: .forecast)
        try keyed.encode(metadata, forKey: .metadata)
    }
}

extension Forecast where Element == DayWeather {
    public init(from decoder: any Decoder) throws {
        let keyed = try decoder.container(keyedBy: ForecastKeys.self)
        self.init(
            forecast: try keyed.decode([DayWeather].self, forKey: .forecast),
            metadata: try keyed.decode(WeatherMetadata.self, forKey: .metadata))
    }

    public func encode(to encoder: any Encoder) throws {
        var keyed = encoder.container(keyedBy: ForecastKeys.self)
        try keyed.encode(forecast, forKey: .forecast)
        try keyed.encode(metadata, forKey: .metadata)
    }
}

// MARK: Statistics and summaries

public struct HourlyWeatherStatistics<T>: Codable, Equatable, Sendable, RandomAccessCollection
where T: Decodable, T: Encodable, T: Equatable, T: Sendable {
    public typealias Element = T
    public typealias Index = Int
    public var hours: [T]
    public var baselineStartDate: Date
    public var metadata: WeatherMetadata
    public var startIndex: Index { return hours.startIndex }
    public var endIndex: Index { return hours.endIndex }
    public subscript(position: Index) -> Element { return hours[position] }
}

public struct DailyWeatherStatistics<T>: Codable, Equatable, Sendable, RandomAccessCollection
where T: Decodable, T: Encodable, T: Equatable, T: Sendable {
    public typealias Element = T
    public typealias Index = Int
    public var days: [T]
    public var baselineStartDate: Date
    public var metadata: WeatherMetadata
    public var startIndex: Index { return days.startIndex }
    public var endIndex: Index { return days.endIndex }
    public subscript(position: Index) -> Element { return days[position] }
}

public struct MonthlyWeatherStatistics<T>: Codable, Equatable, Sendable, RandomAccessCollection
where T: Decodable, T: Encodable, T: Equatable, T: Sendable {
    public typealias Element = T
    public typealias Index = Int
    public var months: [T]
    public var baselineStartDate: Date
    public var metadata: WeatherMetadata
    public var startIndex: Index { return months.startIndex }
    public var endIndex: Index { return months.endIndex }
    public subscript(position: Index) -> Element { return months[position] }
}

public struct DailyWeatherSummary<T>: Codable, Equatable, Sendable, RandomAccessCollection
where T: Decodable, T: Encodable, T: Equatable, T: Sendable {
    public typealias Element = T
    public typealias Index = Int
    public var days: [T]
    public var metadata: WeatherMetadata
    public var startIndex: Index { return days.startIndex }
    public var endIndex: Index { return days.endIndex }
    public subscript(position: Index) -> Element { return days[position] }
}

public struct Percentiles<Dimension>: Codable, Equatable, @unchecked Sendable where Dimension: Foundation.Dimension {
    public var p10: Measurement<Dimension>
    public var p50: Measurement<Dimension>
    public var p90: Measurement<Dimension>
}

public struct HourTemperatureStatistics: Codable, Equatable, Sendable {
    public var hour: Int
    public var percentiles: Percentiles<UnitTemperature>
}

public struct DayTemperatureStatistics: Codable, Equatable, Sendable {
    public var day: Int
    public var averageLowTemperature: Measurement<UnitTemperature>
    public var averageHighTemperature: Measurement<UnitTemperature>
}

public struct DayPrecipitationStatistics: Codable, Equatable, Sendable {
    public var day: Int
    public var averagePrecipitationProbability: Double
    public var averagePrecipitationAmount: Measurement<UnitLength>
    public var averageSnowfallAmount: Measurement<UnitLength>
}

public struct MonthTemperatureStatistics: Codable, Equatable, Sendable {
    public var month: Int
    public var averageLowTemperature: Measurement<UnitTemperature>
    public var averageHighTemperature: Measurement<UnitTemperature>
}

public struct MonthPrecipitationStatistics: Codable, Equatable, Sendable {
    public var month: Int
    public var averagePrecipitationProbability: Double
    public var averagePrecipitationAmount: Measurement<UnitLength>
    public var averageSnowfallAmount: Measurement<UnitLength>
}

public struct DayTemperatureSummary: Codable, Equatable, Sendable {
    public var date: Date
    public var lowTemperature: Measurement<UnitTemperature>
    public var highTemperature: Measurement<UnitTemperature>
}

public struct DayPrecipitationSummary: Codable, Equatable, Sendable {
    public var date: Date
    public var precipitationAmount: Measurement<UnitLength>
    public var snowfallAmount: Measurement<UnitLength>
}

// MARK: Comparisons and changes

public struct TrendBaseline<Dimension>: Codable, Equatable where Dimension: Foundation.Dimension {
    public enum Kind: Codable, Equatable, Hashable {
        case mean
    }

    public let kind: TrendBaseline<Dimension>.Kind
    public let value: Measurement<Dimension>
    public let startDate: Date
}

extension TrendBaseline: @unchecked Sendable {}
extension TrendBaseline.Kind: Sendable {}

public struct Trend<Dimension>: Codable, Equatable where Dimension: Foundation.Dimension {
    public var baseline: TrendBaseline<Dimension>
    public var currentValue: Measurement<Dimension>
    public var deviation: Deviation
}

extension Trend: @unchecked Sendable {}

public enum HistoricalComparison: Codable, Equatable {
    case highTemperature(Trend<UnitTemperature>)
    case lowTemperature(Trend<UnitTemperature>)
    case precipitationAmount(Trend<UnitLength>)
    case snowfallAmount(Trend<UnitLength>)
}

extension HistoricalComparison: Sendable {}

public struct HistoricalComparisons: Codable, Equatable, RandomAccessCollection {
    public typealias Element = HistoricalComparison
    public typealias Index = Int
    public var comparisons: [HistoricalComparison]
    public var metadata: WeatherMetadata
    public var startIndex: Index { return comparisons.startIndex }
    public var endIndex: Index { return comparisons.endIndex }
    public subscript(position: Index) -> Element { return comparisons[position] }
}

extension HistoricalComparisons: Sendable {}

public struct WeatherChange {
    @frozen public enum Direction {
        case increase
        case decrease
        case steady
    }

    public var date: Date
    public var highTemperature: WeatherChange.Direction
    public var lowTemperature: WeatherChange.Direction
    public var dayPrecipitationAmount: WeatherChange.Direction
    public var nightPrecipitationAmount: WeatherChange.Direction
}

extension WeatherChange: Equatable {}
extension WeatherChange.Direction: Equatable {}
extension WeatherChange.Direction: Hashable {}
extension WeatherChange: Codable {}
extension WeatherChange.Direction: Codable {}
extension WeatherChange: Sendable {}
extension WeatherChange.Direction: Sendable {}

public struct WeatherChanges: RandomAccessCollection {
    public typealias Element = WeatherChange
    public typealias Index = Int
    public var changes: [WeatherChange]
    public var metadata: WeatherMetadata
    public var startIndex: Index { return changes.startIndex }
    public var endIndex: Index { return changes.endIndex }
    public subscript(position: Index) -> Element { return changes[position] }
}

extension WeatherChanges: Equatable {}
extension WeatherChanges: Codable {}
extension WeatherChanges: Sendable {}

// MARK: Alerts

public struct WeatherAlert {
    public var detailsURL: URL
    public var source: String
    public var summary: String
    public var region: String?
    public var severity: WeatherSeverity
    public var metadata: WeatherMetadata
    public var endDate: Date?
}

extension WeatherAlert: Equatable {}
extension WeatherAlert: Codable {}
extension WeatherAlert: Sendable {}

public struct WeatherAvailability {
    public var minuteAvailability: WeatherAvailability.AvailabilityKind
    public var alertAvailability: WeatherAvailability.AvailabilityKind

    public enum AvailabilityKind: String, Codable, Hashable, Equatable {
        case available
        case temporarilyUnavailable
        case unsupported
        case unknown
    }
}

extension WeatherAvailability: Equatable {}
extension WeatherAvailability: Codable {}
extension WeatherAvailability: Sendable {}
extension WeatherAvailability.AvailabilityKind: Sendable {}
