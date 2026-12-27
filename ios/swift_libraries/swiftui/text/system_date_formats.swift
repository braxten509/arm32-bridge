// Formats the difference between a changing date and a fixed date.
//
// Used by views that show an offset or a relative date.
// Uses the selected calendar to count fields and Foundation to localize them.
//
// Main parts, in order: date fields, offsets, relative dates, and style factories.

import Foundation

private typealias DateField = Date.ComponentsFormatStyle.Field

private struct DateDifference: Hashable, Codable, Sendable {
    static let fields: [(DateField, Calendar.Component, NSCalendar.Unit)] = [
        (.year, .year, .year), (.month, .month, .month), (.week, .weekOfMonth, .weekOfMonth),
        (.day, .day, .day), (.hour, .hour, .hour), (.minute, .minute, .minute), (.second, .second, .second)
    ]

    let anchor: Date
    let fields: Set<DateField>
    let maximumFields: Int
    var calendar = Calendar.autoupdatingCurrent
    var locale = Locale.autoupdatingCurrent

    func components(at date: Date) -> [(DateField, Int)] {
        let allowed = Self.fields.filter { fields.contains($0.0) }
        guard let last = allowed.last else { return [] }
        let values = calendar.dateComponents(Set(allowed.map { $0.1 }), from: min(anchor, date), to: max(anchor, date))
        let nonzero = allowed.compactMap { field, component, _ in
            values.value(for: component).flatMap { $0 == 0 ? nil : (field, $0) }
        }
        return nonzero.isEmpty ? [(last.0, 0)] : Array(nonzero.prefix(max(maximumFields, 1)))
    }

    func words(
        at date: Date, units: DateComponentsFormatter.UnitsStyle = .abbreviated, limit: Int? = nil
    ) -> String {
        let components = components(at: date)
        let pairs = components.prefix(limit ?? components.count)
        guard !pairs.isEmpty else { return "" }
        var usedCalendar = calendar
        usedCalendar.locale = locale
        let formatter = DateComponentsFormatter()
        formatter.calendar = usedCalendar
        formatter.unitsStyle = units
        formatter.allowedUnits = []
        var values = DateComponents()
        for (field, value) in pairs {
            guard let (_, component, unit) = Self.fields.first(where: { $0.0 == field }) else { continue }
            formatter.allowedUnits.insert(unit)
            values.setValue(value, for: component)
        }
        return formatter.string(from: values) ?? ""
    }
}

private func dateFormatBoundary(
    from date: Date, forward: Bool, format: (Date) -> AttributedString
) -> Date? {
    let original = format(date)
    let sign: TimeInterval = forward ? 1 : -1
    var end: TimeInterval = 1
    var start: TimeInterval = 0
    while end <= 4_000_000_000 {
        if format(date.addingTimeInterval(sign * end)) != original {
            while end - start > 0.000_01 {
                let middle = start + (end - start) / 2
                if format(date.addingTimeInterval(sign * middle)) == original {
                    start = middle
                } else {
                    end = middle
                }
            }
            return date.addingTimeInterval(sign * end)
        }
        start = end
        end *= 2
    }
    return nil
}

extension SystemFormatStyle {
    public struct DateOffset: DiscreteFormatStyle, Sendable {
        public typealias FormatInput = Date
        public typealias FormatOutput = AttributedString
        private var difference: DateDifference
        private let sign: NumberFormatStyleConfiguration.SignDisplayStrategy

        public init(
            to anchor: Date,
            allowedFields: Set<Date.ComponentsFormatStyle.Field> = [
                .year, .month, .week, .day, .hour, .minute, .second
            ],
            maxFieldCount: Int = 2, sign: NumberFormatStyleConfiguration.SignDisplayStrategy = .automatic
        ) {
            difference = DateDifference(anchor: anchor, fields: allowedFields, maximumFields: maxFieldCount)
            self.sign = sign
        }

        public func calendar(_ calendar: Calendar) -> Self {
            var result = self
            result.difference.calendar = calendar
            return result
        }

        public func locale(_ locale: Locale) -> Self {
            var result = self
            result.difference.locale = locale
            return result
        }

        public func format(_ referenceDate: Date) -> AttributedString {
            let words = difference.words(at: referenceDate)
            guard !words.isEmpty else { return AttributedString() }
            let value = difference.components(at: referenceDate).first?.1 ?? 0
            let direction = referenceDate > difference.anchor ? -1 : 1
            let style = IntegerFormatStyle<Int>(locale: difference.locale)
            let number = style.sign(strategy: sign).format(value * direction)
            let magnitude = style.format(value)
            let prefix = number.range(of: magnitude).map { String(number[..<$0.lowerBound]) } ?? ""
            return AttributedString(prefix + words)
        }

        public func discreteInput(after referenceDate: Date) -> Date? {
            difference.fields.isEmpty ? nil : dateFormatBoundary(from: referenceDate, forward: true, format: format)
        }
        public func discreteInput(before referenceDate: Date) -> Date? {
            difference.fields.isEmpty ? nil : dateFormatBoundary(from: referenceDate, forward: false, format: format)
        }
        public func input(after referenceDate: Date) -> Date? { discreteInput(after: referenceDate) }
        public func input(before referenceDate: Date) -> Date? { discreteInput(before: referenceDate) }
    }

    public struct DateReference: DiscreteFormatStyle, Sendable {
        public typealias FormatInput = Date
        public typealias FormatOutput = AttributedString
        private var difference: DateDifference
        private let threshold: Date.RelativeFormatStyle.Field

        public init(
            to date: Date,
            allowedFields: Set<Date.RelativeFormatStyle.Field> = [.year, .month, .day, .hour, .minute],
            maxFieldCount: Int = 2, thresholdField: Date.RelativeFormatStyle.Field = .day
        ) {
            difference = DateDifference(anchor: date, fields: allowedFields, maximumFields: maxFieldCount)
            threshold = thresholdField
        }

        public func calendar(_ calendar: Calendar) -> Self {
            var result = self
            result.difference.calendar = calendar
            return result
        }

        public func locale(_ locale: Locale) -> Self {
            var result = self
            result.difference.locale = locale
            return result
        }

        public func format(_ referenceDate: Date) -> AttributedString {
            guard let first = difference.components(at: referenceDate).first else { return AttributedString() }
            let order = DateDifference.fields.map { $0.0 }
            let position = order.firstIndex(of: first.0) ?? order.count
            let thresholdPosition = order.firstIndex(of: threshold) ?? order.count
            let style = Date.AnchoredRelativeFormatStyle(
                anchor: referenceDate, allowedFields: position <= thresholdPosition ? [first.0] : difference.fields,
                presentation: position <= thresholdPosition ? .named : .numeric,
                unitsStyle: .wide, locale: difference.locale, calendar: difference.calendar
            )
            var words = style.format(difference.anchor)
            if position > thresholdPosition {
                let firstField = difference.words(at: referenceDate, units: .full, limit: 1)
                let fields = difference.words(at: referenceDate, units: .full)
                if !firstField.isEmpty, let range = words.range(of: firstField) {
                    words.replaceSubrange(range, with: fields)
                }
            }
            return AttributedString(words)
        }

        public func discreteInput(after referenceDate: Date) -> Date? {
            difference.fields.isEmpty ? nil : dateFormatBoundary(from: referenceDate, forward: true, format: format)
        }
        public func discreteInput(before referenceDate: Date) -> Date? {
            difference.fields.isEmpty ? nil : dateFormatBoundary(from: referenceDate, forward: false, format: format)
        }
        public func input(after referenceDate: Date) -> Date? { discreteInput(after: referenceDate) }
        public func input(before referenceDate: Date) -> Date? { discreteInput(before: referenceDate) }
    }
}

extension FormatStyle where Self == SystemFormatStyle.DateOffset {
    public static func offset(
        to date: Date,
        allowedFields: Set<Date.ComponentsFormatStyle.Field> = [.year, .month, .day, .hour, .minute, .second],
        maxFieldCount: Int = 2, sign: NumberFormatStyleConfiguration.SignDisplayStrategy = .automatic
    ) -> SystemFormatStyle.DateOffset {
        .init(to: date, allowedFields: allowedFields, maxFieldCount: maxFieldCount, sign: sign)
    }
}

extension FormatStyle where Self == SystemFormatStyle.DateReference {
    public static func reference(
        to date: Date, allowedFields: Set<Date.RelativeFormatStyle.Field> = [.year, .month, .day, .hour, .minute],
        maxFieldCount: Int = 2, thresholdField: Date.RelativeFormatStyle.Field = .day
    ) -> SystemFormatStyle.DateReference {
        .init(to: date, allowedFields: allowedFields, maxFieldCount: maxFieldCount, thresholdField: thresholdField)
    }
}
