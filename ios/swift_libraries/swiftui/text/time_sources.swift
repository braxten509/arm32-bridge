// Supplies changing time values to text formatters.
//
// Used by text that formats dates, intervals or offsets as time passes.
// Uses the date supplied by the current view update.
//
// Main parts, in order: time sources and their date ranges.

import Foundation

public struct TimeDataSource<Value> {
    let value: @Sendable (Date) -> Value

    public static var currentDate: TimeDataSource<Date> { TimeDataSource<Date>(value: { $0 }) }

    public static func durationOffset(to date: Date) -> TimeDataSource<Duration> {
        TimeDataSource<Duration>(value: { .seconds(date.timeIntervalSince($0)) })
    }

    public static func dateRange(startingAt date: Date) -> TimeDataSource<Range<Date>> {
        TimeDataSource<Range<Date>>(value: { date..<max(date, $0) })
    }

    public static func dateRange(endingAt date: Date) -> TimeDataSource<Range<Date>> {
        TimeDataSource<Range<Date>>(value: { min($0, date)..<date })
    }
}

extension TimeDataSource: Sendable where Value: Sendable {}
