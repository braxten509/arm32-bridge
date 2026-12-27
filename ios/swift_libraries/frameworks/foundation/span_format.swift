// Spans between two dates as text, such as "1 hour, 23 minutes".
//
// Used by: `(start..<end).formatted(.components(style:))`, `.timeDuration`, relative dates (for the kinds of fields)
// and the toolkit's timer texts.
// Uses: Calendar's counting, ICUMeasurementNumberFormatter for each part and ICUListFormatter to join them.
//
// Main parts, in order: Date.ComponentsFormatStyle with its Field and Style, counting and writing the parts,
// the moments where the text changes, and the short names.

extension Date {
    /// Turns the span between two dates into text, part by part.
    public struct ComponentsFormatStyle : Foundation.FormatStyle, Codable, Hashable, Sendable {
        /// A part of a span.
        public struct Field : Codable, Hashable, Sendable {
            enum Option : Int, Codable, Hashable, CaseIterable, Comparable {
                case year, month, week, day, hour, minute, second

                var component: Calendar.Component {
                    switch self {
                    case .year: .year
                    case .month: .month
                    case .week: .weekOfMonth
                    case .day: .day
                    case .hour: .hour
                    case .minute: .minute
                    case .second: .second
                    }
                }

                init?(component: Calendar.Component) {
                    switch component {
                    case .year: self = .year
                    case .month: self = .month
                    case .weekOfYear, .weekOfMonth: self = .week
                    case .day: self = .day
                    case .hour: self = .hour
                    case .minute: self = .minute
                    case .second: self = .second
                    default: return nil
                    }
                }

                /// Shorter parts come first.
                static func <(first: Self, second: Self) -> Bool { first.rawValue > second.rawValue }

                var unitName: String {
                    switch self {
                    case .year: "year"
                    case .month: "month"
                    case .week: "week"
                    case .day: "day"
                    case .hour: "hour"
                    case .minute: "minute"
                    case .second: "second"
                    }
                }
            }

            var option: Option

            public static var year: Field { .init(option: .year) }
            public static var month: Field { .init(option: .month) }
            public static var week: Field { .init(option: .week) }
            public static var day: Field { .init(option: .day) }
            public static var hour: Field { .init(option: .hour) }
            public static var minute: Field { .init(option: .minute) }
            public static var second: Field { .init(option: .second) }
        }

        /// How the parts are written.
        public struct Style : Codable, Hashable, Sendable {
            enum Option : Int, Codable, Hashable {
                case wide, abbreviated, condensedAbbreviated, narrow, spellOut, positional
            }

            var option: Option

            /// "1 hour, 2 minutes"
            public static var wide: Style { .init(option: .wide) }
            /// "1 hr, 2 min"
            public static var abbreviated: Style { .init(option: .abbreviated) }
            /// "1hr 2min"
            public static var condensedAbbreviated: Style { .init(option: .condensedAbbreviated) }
            /// "1h 2m"
            public static var narrow: Style { .init(option: .narrow) }
            /// "one hour, two minutes"
            public static var spellOut: Style { .init(option: .spellOut) }
            /// "1:02:00"
            static var positional: Style { .init(option: .positional) }
        }

        public var style: Style
        public var fields: Set<Field>?
        public var calendar: Calendar
        public var locale: Locale
        /// Whether the later date is the one that moves when time goes on.
        public var isPositive: Bool = true

        public init(
            style: Style,
            locale: Locale = .autoupdatingCurrent,
            calendar: Calendar = .autoupdatingCurrent,
            fields: Set<Field>? = nil
        ) {
            self.style = style
            self.fields = fields
            self.locale = locale
            self.calendar = calendar
        }

        public func calendar(_ calendar: Calendar) -> Self {
            var style = self
            style.calendar = calendar
            return style
        }

        public func locale(_ locale: Locale) -> Self {
            var style = self
            style.locale = locale
            return style
        }

        /// The parts asked for, longest first.
        private var kinds: [Field.Option] {
            if let fields, !fields.isEmpty { return fields.map(\.option).sorted(by: >) }
            return style.option == .positional ? [.hour, .minute, .second] : Field.Option.allCases
        }

        /// How often each part fits between the dates.
        private func amounts(_ span: Range<Date>) -> [(kind: Field.Option, amount: Int)] {
            let kinds = kinds
            let counted = calendar.dateComponents(
                Set(kinds.map(\.component)), from: span.lowerBound, to: span.upperBound
            )
            return kinds.map { kind in
                let amount = kind == .week ? counted.weekOfMonth ?? counted.weekOfYear : counted.value(
                    for: kind.component
                )
                return (kind, amount == nil || amount == NSDateComponentUndefined ? 0 : amount!)
            }
        }

        public func format(_ v: Range<Date>) -> String {
            let all = amounts(v)
            if style.option == .positional { return clock(all) }
            var shown = all.filter { $0.amount != 0 }
            if shown.isEmpty, let last = all.last { shown = [last] }
            let texts = shown.map { text($0.kind, $0.amount) }
            return joined(texts)
        }

        /// "1:02:03", without the leading parts that are zero.
        private func clock(_ parts: [(kind: Field.Option, amount: Int)]) -> String {
            let shown = parts.drop { $0.amount == 0 }
            guard !shown.isEmpty else { return IntegerFormatStyle<Int>(locale: locale).format(0) }
            return shown.enumerated().map { place, part in
                let digits = IntegerFormatStyle<Int>(locale: locale)
                return digits.precision(.integerLength((place == 0 ? 1 : 2)...)).format(part.amount)
            }.joined(separator: ":")
        }

        private func text(_ kind: Field.Option, _ amount: Int) -> String {
            let width: ICUMeasurementNumberFormatter.UnitWidth
            switch style.option {
            case .wide, .spellOut, .positional: width = .wide
            case .abbreviated, .condensedAbbreviated: width = .abbreviated
            case .narrow: width = .narrow
            }
            let skeleton = ICUMeasurementNumberFormatter.skeleton(
                "measure-unit/duration-\(kind.unitName)", width: width, usage: nil, numberFormatStyle: nil)
            guard let formatter = ICUMeasurementNumberFormatter.create(for: skeleton, locale: locale) else {
                return "\(amount) \(kind.unitName)"
            }
            if style.option == .spellOut { return spelled(formatter.attributedFormat(.integer(Int64(amount))), amount) }
            let made = formatter.format(Int64(amount)) ?? "\(amount) \(kind.unitName)"
            return style.option == .condensedAbbreviated ? made.filter { !$0.isWhitespace } : made
        }

        /// The text with its digits written as words.
        private func spelled(_ text: AttributedString, _ amount: Int) -> String {
            let words = DescriptiveNumberFormatConfiguration.Collection(presentation: .spellOut)
            guard let writer = ICULegacyNumberFormatter.formatter(for: .descriptive(words), locale: locale),
                let written = writer.format(Int64(amount))
            else { return String(text.characters) }
            var made = "", replaced = false
            for run in text.runs {
                guard run.measurement == .value else {
                    made += String(text[run.range].characters)
                    continue
                }
                if !replaced { made += written }
                replaced = true
            }
            return made
        }

        private func joined(_ texts: [String]) -> String {
            guard texts.count > 1 else { return texts.first ?? "" }
            return ICUListFormatter.unitFormatter(locale: locale, width: listWidth).format(strings: texts)
        }

        /// How wide the marks between the parts are: 0 full, 1 short, 2 narrow.
        private var listWidth: Int {
            switch style.option {
            case .wide, .spellOut, .positional: 0
            case .abbreviated: 1
            case .condensedAbbreviated, .narrow: 2
            }
        }
    }
}

extension ICUListFormatter {
    /// The joiner for the parts of one amount ("1 ft, 2 in").
    static func unitFormatter(locale: Locale, width: Int) -> ICUListFormatter {
        let signature = Signature(localeIdentifier: locale.identifier, listType: 2, width: width)
        return cache.formatter(for: signature) { ICUListFormatter(signature: signature) }
    }
}

extension Date.ComponentsFormatStyle : DiscreteFormatStyle {
    /// The shortest part shown, whose steps change the text.
    private var step: Calendar.Component { kinds.last?.component ?? .second }

    /// The span with its moving end shifted to the `count`th step.
    private func span(_ input: Range<Date>, steps count: Int) -> Range<Date>? {
        if isPositive {
            guard let end = calendar.date(byAdding: step, value: count, to: input.lowerBound),
                end >= input.lowerBound else {
                return nil
            }
            return input.lowerBound..<end
        }
        guard let start = calendar.date(byAdding: step, value: -count, to: input.upperBound),
            start <= input.upperBound else {
            return nil
        }
        return start..<input.upperBound
    }

    /// How many whole steps fit into a span.
    private func steps(_ input: Range<Date>) -> Int {
        let part = step
        let counted = calendar.dateComponents([part], from: input.lowerBound, to: input.upperBound)
        return (part == .weekOfMonth ? counted.weekOfMonth ?? counted.weekOfYear : counted.value(for: part)) ?? 0
    }

    public func discreteInput(before input: Range<Date>) -> Range<Date>? {
        let count = steps(input)
        guard count > 0, let edge = span(input, steps: count) else { return nil }
        if isPositive {
            let end = Date(timeIntervalSinceReferenceDate: edge.upperBound.timeIntervalSinceReferenceDate.nextDown)
            return end >= input.lowerBound ? input.lowerBound..<end : nil
        }
        let start = Date(timeIntervalSinceReferenceDate: edge.lowerBound.timeIntervalSinceReferenceDate.nextUp)
        return start <= input.upperBound ? start..<input.upperBound : nil
    }

    public func discreteInput(after input: Range<Date>) -> Range<Date>? {
        span(input, steps: steps(input) + 1)
    }

    public func input(before input: Range<Date>) -> Range<Date>? {
        if isPositive {
            let end = Date(timeIntervalSinceReferenceDate: input.upperBound.timeIntervalSinceReferenceDate.nextDown)
            return end >= input.lowerBound ? input.lowerBound..<end : nil
        }
        let start = Date(timeIntervalSinceReferenceDate: input.lowerBound.timeIntervalSinceReferenceDate.nextUp)
        return start <= input.upperBound ? start..<input.upperBound : nil
    }

    public func input(after input: Range<Date>) -> Range<Date>? {
        if isPositive {
            return input.lowerBound..<Date(
                timeIntervalSinceReferenceDate: input.upperBound.timeIntervalSinceReferenceDate.nextUp
            )
        }
        return Date(
            timeIntervalSinceReferenceDate: input.lowerBound.timeIntervalSinceReferenceDate.nextDown
        )..<input.upperBound
    }
}

extension FormatStyle where Self == Date.ComponentsFormatStyle {
    /// The span as parts with their names.
    public static func components(
        style: Date.ComponentsFormatStyle.Style, fields: Set<Date.ComponentsFormatStyle.Field>? = nil
    ) -> Self {
        Self(style: style, fields: fields)
    }

    /// The span as a clock shows it, "1:23:45".
    public static var timeDuration: Date.ComponentsFormatStyle { Self(style: .positional) }
}
