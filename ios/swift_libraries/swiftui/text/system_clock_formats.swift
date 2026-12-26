// Formats bounded timers and elapsed time as a changing clock.
//
// Used by views that show the current time against a saved date.
// Uses Foundation locale settings for digits and the decimal separator.
//
// Main parts, in order: clock arithmetic, timers, and stopwatches.

import Foundation

public enum SystemFormatStyle: Sendable {}

private struct ClockFormat: Hashable, Codable, Sendable {
    let showsHours: Bool
    let maximumFields: Int
    let precision: Duration
    var locale = Locale.autoupdatingCurrent

    private var quantum: Double {
        let parts = precision.components
        let seconds = Double(parts.seconds) + Double(parts.attoseconds) / 1e18
        return max(seconds, 0.000_001)
    }

    func words(_ seconds: Double, countingDown: Bool) -> AttributedString {
        let step = quantum
        let units = seconds / step
        let value = max(0, (countingDown ? ceil(units) : floor(units)) * step)
        let whole = Int64(min(value.rounded(.down), Double(Int64.max >> 1)))
        let hours = showsHours && maximumFields >= 3 && whole >= 3600
        let formatter = NumberFormatter()
        formatter.locale = locale
        formatter.usesGroupingSeparator = false
        func digits(_ value: Int64, places: Int) -> String {
            formatter.minimumIntegerDigits = places
            return formatter.string(from: NSNumber(value: value)) ?? String(value)
        }
        if maximumFields <= 1 { return AttributedString(digits(whole, places: 1)) }
        var components: [String] = []
        if hours { components.append(digits(whole / 3600, places: 1)) }
        components.append(digits(hours ? whole / 60 % 60 : whole / 60, places: hours ? 2 : 1))
        components.append(digits(whole % 60, places: 2))
        var result = components.joined(separator: ":")
        if step < 1 && components.count < maximumFields {
            var places = 1
            var multiplier = 10.0
            while places < 6 && multiplier * step < 0.999 {
                places += 1
                multiplier *= 10
            }
            let fraction = Int64(((value - Double(whole)) * multiplier).rounded())
            result += (formatter.decimalSeparator ?? ".") + digits(fraction, places: places)
        }
        return AttributedString(result)
    }

    func next(_ date: Date, origin: Date, forward: Bool) -> Date {
        let units = date.timeIntervalSince(origin) / quantum
        let boundary = forward ? floor(units) + 1 : ceil(units) - 1
        let result = origin.addingTimeInterval(boundary * quantum)
        if forward ? result > date : result < date { return result }
        return origin.addingTimeInterval((boundary + (forward ? 1 : -1)) * quantum)
    }
}

extension SystemFormatStyle {
    public struct Timer: DiscreteFormatStyle, Sendable {
        public typealias FormatInput = Date
        public typealias FormatOutput = AttributedString
        private let interval: Range<Date>
        private let countingDown: Bool
        private var clock: ClockFormat

        public init(
            countingDownIn interval: Range<Date>, showsHours: Bool = true, maxFieldCount: Int = 3,
            maxPrecision: Duration = .seconds(1)
        ) {
            self.init(interval, true, showsHours, maxFieldCount, maxPrecision)
        }

        public init(
            countingUpIn interval: Range<Date>, showsHours: Bool = true, maxFieldCount: Int = 3,
            maxPrecision: Duration = .seconds(1)
        ) {
            self.init(interval, false, showsHours, maxFieldCount, maxPrecision)
        }

        private init(_ interval: Range<Date>, _ down: Bool, _ hours: Bool, _ fields: Int, _ precision: Duration) {
            self.interval = interval
            countingDown = down
            clock = ClockFormat(showsHours: hours, maximumFields: fields, precision: precision)
        }

        public func locale(_ locale: Locale) -> Self {
            var result = self
            result.clock.locale = locale
            return result
        }

        public func format(_ input: Date) -> AttributedString {
            let date = min(max(input, interval.lowerBound), interval.upperBound)
            let seconds = countingDown
                ? interval.upperBound.timeIntervalSince(date) : date.timeIntervalSince(interval.lowerBound)
            return clock.words(seconds, countingDown: countingDown)
        }

        public func discreteInput(before input: Date) -> Date? { boundary(input, forward: false) }
        public func discreteInput(after input: Date) -> Date? { boundary(input, forward: true) }

        private func boundary(_ input: Date, forward: Bool) -> Date? {
            guard !interval.isEmpty else { return nil }
            if forward && input >= interval.upperBound { return nil }
            if !forward && input <= interval.lowerBound { return nil }
            let date = min(max(input, interval.lowerBound), interval.upperBound)
            let origin = countingDown ? interval.upperBound : interval.lowerBound
            let step = clock.next(date, origin: origin, forward: forward)
            return min(max(step, interval.lowerBound), interval.upperBound)
        }
    }

    public struct Stopwatch: DiscreteFormatStyle, Sendable {
        public typealias FormatInput = Date
        public typealias FormatOutput = AttributedString
        private let start: Date
        private var clock: ClockFormat

        public init(
            startingAt startDate: Date, showsHours: Bool = true, maxFieldCount: Int = 4,
            maxPrecision: Duration = .milliseconds(10)
        ) {
            start = startDate
            clock = ClockFormat(showsHours: showsHours, maximumFields: maxFieldCount, precision: maxPrecision)
        }

        public func locale(_ locale: Locale) -> Self {
            var result = self
            result.clock.locale = locale
            return result
        }

        public func format(_ input: Date) -> AttributedString {
            clock.words(max(0, input.timeIntervalSince(start)), countingDown: false)
        }

        public func discreteInput(before input: Date) -> Date? {
            guard input > start else { return nil }
            return max(start, clock.next(input, origin: start, forward: false))
        }

        public func discreteInput(after input: Date) -> Date? {
            clock.next(max(input, start), origin: start, forward: true)
        }
    }
}

extension FormatStyle where Self == SystemFormatStyle.Timer {
    public static func timer(
        countingDownIn interval: Range<Date>, showsHours: Bool = true, maxFieldCount: Int = 3,
        maxPrecision: Duration = .seconds(1)
    ) -> SystemFormatStyle.Timer {
        .init(countingDownIn: interval, showsHours: showsHours, maxFieldCount: maxFieldCount,
              maxPrecision: maxPrecision)
    }

    public static func timer(
        countingUpIn interval: Range<Date>, showsHours: Bool = true, maxFieldCount: Int = 3,
        maxPrecision: Duration = .seconds(1)
    ) -> SystemFormatStyle.Timer {
        .init(countingUpIn: interval, showsHours: showsHours, maxFieldCount: maxFieldCount,
              maxPrecision: maxPrecision)
    }
}

extension FormatStyle where Self == SystemFormatStyle.Stopwatch {
    public static func stopwatch(
        startingAt startDate: Date, showsHours: Bool = true, maxFieldCount: Int = 4,
        maxPrecision: Duration = .milliseconds(10)
    ) -> SystemFormatStyle.Stopwatch {
        .init(startingAt: startDate, showsHours: showsHours, maxFieldCount: maxFieldCount,
              maxPrecision: maxPrecision)
    }
}
