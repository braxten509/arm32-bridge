// Asking for the weather. There is no weather service for this phone, so every asking throws.
//
// Used by programs that import WeatherKit.
// Uses nothing: no request leaves the phone.
//
// Main parts, in order: the error, the attribution, the queries, then the service.

import CoreLocation
import Foundation

public enum WeatherError: LocalizedError {
    case permissionDenied
    case unknown

    public var errorDescription: String? {
        return self == .permissionDenied ? "Permission denied" : "Unknown error"
    }

    public var failureReason: String? {
        guard self == .permissionDenied else { return nil }
        return "An error was encountered upon retrieving WeatherKit data. This can happen if the API key is "
            + "revoked, the token is incorrectly formatted, or if the requested operation is not allowed."
    }

    public var helpAnchor: String? { return nil }

    public var recoverySuggestion: String? {
        guard self == .permissionDenied else { return nil }
        return "Contact the developer of this application and provide the encountered error message."
    }
}

public struct WeatherAttribution {
    public var serviceName: String { return "Weather" }
    public var legalPageURL: URL { return legal }
    public var squareMarkURL: URL { return mark }
    public var combinedMarkDarkURL: URL { return dark }
    public var combinedMarkLightURL: URL { return light }
    public var legalAttributionText: String { return "" }

    private var legal: URL
    private var mark: URL
    private var dark: URL
    private var light: URL
}

extension WeatherAttribution: Equatable {}
extension WeatherAttribution: Codable {}
extension WeatherAttribution: Sendable {}

/// Which part of the weather a query asks for.
public struct WeatherQuery<T> {
    private let name: String

    public static var current: WeatherQuery<CurrentWeather> { return .init(name: "current") }
    public static var minute: WeatherQuery<Forecast<MinuteWeather>?> { return .init(name: "minute") }
    public static var hourly: WeatherQuery<Forecast<HourWeather>> { return .init(name: "hourly") }
    public static var daily: WeatherQuery<Forecast<DayWeather>> { return .init(name: "daily") }
    public static var alerts: WeatherQuery<[WeatherAlert]?> { return .init(name: "alerts") }
    public static var availability: WeatherQuery<WeatherAvailability> { return .init(name: "availability") }
    public static var changes: WeatherQuery<WeatherChanges?> { return .init(name: "changes") }
    public static var historicalComparisons: WeatherQuery<HistoricalComparisons?> {
        return .init(name: "historicalComparisons")
    }
}

extension WeatherQuery where T == Forecast<DayWeather> {
    public static func daily(startDate: Date, endDate: Date) -> WeatherQuery<T> { return .init(name: "daily") }
}

extension WeatherQuery where T == Forecast<HourWeather> {
    public static func hourly(startDate: Date, endDate: Date) -> WeatherQuery<T> { return .init(name: "hourly") }
}

extension WeatherQuery: Sendable {}

public struct DailyWeatherStatisticsQuery<T> where T: Decodable, T: Encodable, T: Equatable, T: Sendable {
    private let name: String

    public static var temperature: DailyWeatherStatisticsQuery<DayTemperatureStatistics> {
        return .init(name: "temperature")
    }
    public static var precipitation: DailyWeatherStatisticsQuery<DayPrecipitationStatistics> {
        return .init(name: "precipitation")
    }
}

extension DailyWeatherStatisticsQuery: Sendable {}

public struct MonthlyWeatherStatisticsQuery<T> where T: Decodable, T: Encodable, T: Equatable, T: Sendable {
    private let name: String

    public static var temperature: MonthlyWeatherStatisticsQuery<MonthTemperatureStatistics> {
        return .init(name: "temperature")
    }
    public static var precipitation: MonthlyWeatherStatisticsQuery<MonthPrecipitationStatistics> {
        return .init(name: "precipitation")
    }
}

extension MonthlyWeatherStatisticsQuery: Sendable {}

public struct HourlyWeatherStatisticsQuery<T> where T: Decodable, T: Encodable, T: Equatable, T: Sendable {
    private let name: String

    public static var temperature: HourlyWeatherStatisticsQuery<HourTemperatureStatistics> {
        return .init(name: "temperature")
    }
}

extension HourlyWeatherStatisticsQuery: Sendable {}

public struct DailyWeatherSummaryQuery<T> where T: Decodable, T: Encodable, T: Equatable, T: Sendable {
    private let name: String

    public static var temperature: DailyWeatherSummaryQuery<DayTemperatureSummary> {
        return .init(name: "temperature")
    }
    public static var precipitation: DailyWeatherSummaryQuery<DayPrecipitationSummary> {
        return .init(name: "precipitation")
    }
}

extension DailyWeatherSummaryQuery: Sendable {}

public final class WeatherService: @unchecked Sendable {
    public static let shared = WeatherService()

    private init(shared: Void) {}
    public convenience init() { self.init(shared: ()) }

    public final var attribution: WeatherAttribution {
        get async throws { throw WeatherError.permissionDenied }
    }

    public final func weather(for location: CLLocation) async throws -> Weather {
        throw WeatherError.permissionDenied
    }

    @preconcurrency public final func weather<T>(
        for location: CLLocation, including dataSet: WeatherQuery<T>
    ) async throws -> T where T: Sendable {
        throw WeatherError.permissionDenied
    }

    @preconcurrency public final func weather<T1, T2>(
        for location: CLLocation, including dataSet1: WeatherQuery<T1>, _ dataSet2: WeatherQuery<T2>
    ) async throws -> (T1, T2) where T1: Sendable, T2: Sendable {
        throw WeatherError.permissionDenied
    }

    @preconcurrency public final func weather<T1, T2, T3>(
        for location: CLLocation, including dataSet1: WeatherQuery<T1>, _ dataSet2: WeatherQuery<T2>,
        _ dataSet3: WeatherQuery<T3>
    ) async throws -> (T1, T2, T3) where T1: Sendable, T2: Sendable, T3: Sendable {
        throw WeatherError.permissionDenied
    }

    @preconcurrency public final func weather<T1, T2, T3, T4>(
        for location: CLLocation, including dataSet1: WeatherQuery<T1>, _ dataSet2: WeatherQuery<T2>,
        _ dataSet3: WeatherQuery<T3>, _ dataSet4: WeatherQuery<T4>
    ) async throws -> (T1, T2, T3, T4) where T1: Sendable, T2: Sendable, T3: Sendable, T4: Sendable {
        throw WeatherError.permissionDenied
    }

    @preconcurrency public final func weather<T1, T2, T3, T4, T5>(
        for location: CLLocation, including dataSet1: WeatherQuery<T1>, _ dataSet2: WeatherQuery<T2>,
        _ dataSet3: WeatherQuery<T3>, _ dataSet4: WeatherQuery<T4>, _ dataSet5: WeatherQuery<T5>
    ) async throws -> (T1, T2, T3, T4, T5)
    where T1: Sendable, T2: Sendable, T3: Sendable, T4: Sendable, T5: Sendable {
        throw WeatherError.permissionDenied
    }

    @preconcurrency public final func weather<T1, T2, T3, T4, T5, T6>(
        for location: CLLocation, including dataSet1: WeatherQuery<T1>, _ dataSet2: WeatherQuery<T2>,
        _ dataSet3: WeatherQuery<T3>, _ dataSet4: WeatherQuery<T4>, _ dataSet5: WeatherQuery<T5>,
        _ dataSet6: WeatherQuery<T6>
    ) async throws -> (T1, T2, T3, T4, T5, T6)
    where T1: Sendable, T2: Sendable, T3: Sendable, T4: Sendable, T5: Sendable, T6: Sendable {
        throw WeatherError.permissionDenied
    }

    @preconcurrency public final func weather<each T>(
        for location: CLLocation, including dataSet: repeat WeatherQuery<each T>
    ) async throws -> (repeat each T) where repeat each T: Sendable {
        throw WeatherError.permissionDenied
    }

    public final func dailyStatistics<each T>(
        for location: CLLocation, forDaysIn interval: DateInterval,
        including dataSets: repeat DailyWeatherStatisticsQuery<each T>
    ) async throws -> (repeat DailyWeatherStatistics<each T>)
        where repeat each T: Decodable, repeat each T: Encodable,
        repeat each T: Equatable, repeat each T: Sendable
    {
        throw WeatherError.permissionDenied
    }

    public final func dailyStatistics<each T>(
        for location: CLLocation, including dataSets: repeat DailyWeatherStatisticsQuery<each T>
    ) async throws -> (repeat DailyWeatherStatistics<each T>)
        where repeat each T: Decodable, repeat each T: Encodable,
        repeat each T: Equatable, repeat each T: Sendable
    {
        throw WeatherError.permissionDenied
    }

    public final func dailyStatistics<each T>(
        for location: CLLocation, startDay: Int, endDay: Int,
        including dataSets: repeat DailyWeatherStatisticsQuery<each T>
    ) async throws -> (repeat DailyWeatherStatistics<each T>)
        where repeat each T: Decodable, repeat each T: Encodable,
        repeat each T: Equatable, repeat each T: Sendable
    {
        throw WeatherError.permissionDenied
    }

    public final func dailySummary<each T>(
        for location: CLLocation, forDaysIn interval: DateInterval,
        including dataSets: repeat DailyWeatherSummaryQuery<each T>
    ) async throws -> (repeat DailyWeatherSummary<each T>)
        where repeat each T: Decodable, repeat each T: Encodable,
        repeat each T: Equatable, repeat each T: Sendable
    {
        throw WeatherError.permissionDenied
    }

    public final func dailySummary<each T>(
        for location: CLLocation, including dataSets: repeat DailyWeatherSummaryQuery<each T>
    ) async throws -> (repeat DailyWeatherSummary<each T>)
        where repeat each T: Decodable, repeat each T: Encodable,
        repeat each T: Equatable, repeat each T: Sendable
    {
        throw WeatherError.permissionDenied
    }

    public final func hourlyStatistics<each T>(
        for location: CLLocation, forHoursIn interval: DateInterval,
        including dataSets: repeat HourlyWeatherStatisticsQuery<each T>
    ) async throws -> (repeat HourlyWeatherStatistics<each T>)
        where repeat each T: Decodable, repeat each T: Encodable,
        repeat each T: Equatable, repeat each T: Sendable
    {
        throw WeatherError.permissionDenied
    }

    public final func hourlyStatistics<each T>(
        for location: CLLocation, including dataSets: repeat HourlyWeatherStatisticsQuery<each T>
    ) async throws -> (repeat HourlyWeatherStatistics<each T>)
        where repeat each T: Decodable, repeat each T: Encodable,
        repeat each T: Equatable, repeat each T: Sendable
    {
        throw WeatherError.permissionDenied
    }

    public final func hourlyStatistics<each T>(
        for location: CLLocation, startHour: Int, endHour: Int,
        including dataSets: repeat HourlyWeatherStatisticsQuery<each T>
    ) async throws -> (repeat HourlyWeatherStatistics<each T>)
        where repeat each T: Decodable, repeat each T: Encodable,
        repeat each T: Equatable, repeat each T: Sendable
    {
        throw WeatherError.permissionDenied
    }

    public final func monthlyStatistics<each T>(
        for location: CLLocation, including dataSets: repeat MonthlyWeatherStatisticsQuery<each T>
    ) async throws -> (repeat MonthlyWeatherStatistics<each T>)
        where repeat each T: Decodable, repeat each T: Encodable,
        repeat each T: Equatable, repeat each T: Sendable
    {
        throw WeatherError.permissionDenied
    }

    public final func monthlyStatistics<each T>(
        for location: CLLocation, forMonthsIn interval: DateInterval,
        including dataSets: repeat MonthlyWeatherStatisticsQuery<each T>
    ) async throws -> (repeat MonthlyWeatherStatistics<each T>)
        where repeat each T: Decodable, repeat each T: Encodable,
        repeat each T: Equatable, repeat each T: Sendable
    {
        throw WeatherError.permissionDenied
    }

    public final func monthlyStatistics<each T>(
        for location: CLLocation, startMonth: Int, endMonth: Int,
        including dataSets: repeat MonthlyWeatherStatisticsQuery<each T>
    ) async throws -> (repeat MonthlyWeatherStatistics<each T>)
        where repeat each T: Decodable, repeat each T: Encodable,
        repeat each T: Equatable, repeat each T: Sendable
    {
        throw WeatherError.permissionDenied
    }
}
