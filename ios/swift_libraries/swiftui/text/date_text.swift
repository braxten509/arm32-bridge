// Dates and intervals resolve in the surrounding locale when shown.
//
// Used by Text and localized interpolation.
// Uses Foundation date formatters and the view update clock.
//
// Main parts, in order: date styles, changing storage, and interpolation.

import Foundation

extension Text {
    public struct DateStyle: Hashable, Codable, Sendable {
        enum Kind: String, Codable, Sendable { case time, date, relative, offset, timer }
        let kind: Kind
        public static let time = DateStyle(kind: .time)
        public static let date = DateStyle(kind: .date)
        public static let relative = DateStyle(kind: .relative)
        public static let offset = DateStyle(kind: .offset)
        public static let timer = DateStyle(kind: .timer)
    }

    public init(_ date: Date, style: DateStyle) { self.init(storage: DateText(.date(date, style))) }
    public init(_ dates: ClosedRange<Date>) { self.init(storage: DateText(.interval(dates))) }
    public init(_ interval: DateInterval) { self.init(interval.start...interval.end) }
    public init(
        timerInterval: ClosedRange<Date>, pauseTime: Date? = nil, countsDown: Bool = true, showsHours: Bool = true
    ) {
        self.init(storage: DateText(.timer(timerInterval, pauseTime, countsDown, showsHours)))
    }
}

private final class DateText: AnyTextStorage {
    enum Value: Equatable {
        case date(Date, Text.DateStyle)
        case interval(ClosedRange<Date>)
        case timer(ClosedRange<Date>, Date?, Bool, Bool)
    }

    let value: Value
    init(_ value: Value) { self.value = value }

    override var changesWithTime: Bool {
        switch value {
        case let .date(_, style): return style.kind == .offset || style.kind == .relative || style.kind == .timer
        case .interval: return false
        case let .timer(_, pause, _, _): return pause == nil
        }
    }

    override func matches(_ other: AnyTextStorage) -> Bool { value == (other as? DateText)?.value }

    override func runs(_ environment: EnvironmentValues, _ style: TextRunStyle, _ now: Date) -> NSAttributedString {
        NSAttributedString(string: words(environment, now), attributes: style.attributes(environment))
    }

    private func words(_ environment: EnvironmentValues, _ now: Date) -> String {
        switch value {
        case let .timer(range, pause, down, hours):
            let date = min(max(pause ?? now, range.lowerBound), range.upperBound)
            let seconds = down ? range.upperBound.timeIntervalSince(date) : date.timeIntervalSince(range.lowerBound)
            return Self.clock(seconds, down: down, hours: hours, locale: environment.locale)
        case let .interval(range):
            let formatter = DateIntervalFormatter()
            formatter.calendar = environment.calendar
            formatter.locale = environment.locale
            formatter.timeZone = environment.timeZone
            formatter.dateStyle = .medium
            formatter.timeStyle = .none
            return formatter.string(from: range.lowerBound, to: range.upperBound)
        case let .date(date, style):
            switch style.kind {
            case .time, .date:
                let formatter = DateFormatter()
                formatter.locale = environment.locale
                formatter.calendar = environment.calendar
                formatter.timeZone = environment.timeZone
                formatter.dateStyle = style.kind == .date ? .medium : .none
                formatter.timeStyle = style.kind == .time ? .short : .none
                return formatter.string(from: date)
            case .timer:
                let seconds = date.timeIntervalSince(now)
                return Self.clock(abs(seconds), down: seconds >= 0, hours: true, locale: environment.locale)
            case .relative, .offset:
                let seconds = date.timeIntervalSince(now)
                let formatter = DateComponentsFormatter()
                formatter.calendar = environment.calendar
                formatter.unitsStyle = style.kind == .relative ? .full : .abbreviated
                formatter.allowedUnits = [.year, .month, .day, .hour, .minute, .second]
                formatter.maximumUnitCount = 1
                let words = formatter.string(from: abs(seconds)) ?? "0"
                if style.kind == .relative { return words }
                return (seconds < 0 ? "−" : "+") + words
            }
        }
    }

    private static func clock(_ interval: TimeInterval, down: Bool, hours: Bool, locale: Locale) -> String {
        let seconds = Int(min(max(down ? ceil(interval) : floor(interval), 0), Double(Int32.max)))
        let formatter = NumberFormatter()
        formatter.locale = locale
        formatter.usesGroupingSeparator = false
        func digits(_ number: Int, _ count: Int) -> String {
            formatter.minimumIntegerDigits = count
            return formatter.string(from: NSNumber(value: number)) ?? String(number)
        }
        if hours && seconds >= 3600 {
            return [digits(seconds / 3600, 1), digits(seconds / 60 % 60, 2), digits(seconds % 60, 2)]
                .joined(separator: ":")
        }
        return digits(seconds / 60, 1) + ":" + digits(seconds % 60, 2)
    }
}

extension LocalizedStringKey.StringInterpolation {
    public mutating func appendInterpolation(_ date: Date, style: Text.DateStyle) {
        appendInterpolation(Text(date, style: style))
    }
    public mutating func appendInterpolation(_ dates: ClosedRange<Date>) { appendInterpolation(Text(dates)) }
    public mutating func appendInterpolation(_ interval: DateInterval) { appendInterpolation(Text(interval)) }
    public mutating func appendInterpolation(
        timerInterval: ClosedRange<Date>, pauseTime: Date? = nil, countsDown: Bool = true, showsHours: Bool = true
    ) {
        appendInterpolation(
            Text(
                timerInterval: timerInterval, pauseTime: pauseTime, countsDown: countsDown, showsHours: showsHours))
    }
    public mutating func appendInterpolation(accessibilityName color: Color) { appendInterpolation(color.description) }
}
