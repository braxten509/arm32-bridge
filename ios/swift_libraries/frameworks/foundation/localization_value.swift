// Text to be localized: its key with the values put into it, "Hello \(name)" with the key "Hello %@".
//
// Used by: `String(localized:)`, `AttributedString(localized:)`, LocalizedStringResource and the toolkit's `Text`.
// Uses: format styles for formatted values, Codable for sending a value elsewhere.
// Main parts, in order: LocalizationOptions, LocalizationValue with its interpolation, the values and how each becomes
//   text, their coding, the values that need no format style, and the format codes that compilers put into apps.

extension String {
    /// What fills the places of a localized text.
    public struct LocalizationOptions {
        public var replacements: [any CVarArg]?

        public init() {}
    }

    /// A key with its values.
    public struct LocalizationValue : Equatable, ExpressibleByStringInterpolation {
        var arguments: [FormatArgument]
        var key: String

        /// A place that is filled later.
        public enum Placeholder : Codable, Hashable, Sendable {
            case int, uint, float, double, object
        }

        public init(_ value: String) {
            arguments = []
            key = value
        }

        @_semantics("localization_key.init_literal")
        public init(stringLiteral value: String) { self.init(value) }

        @_semantics("localization_key.init_interpolation")
        public init(stringInterpolation: StringInterpolation) {
            arguments = stringInterpolation.arguments
            key = stringInterpolation.key
        }

        public struct StringInterpolation : StringInterpolationProtocol {
            var arguments: [FormatArgument] = []
            var key = ""
            private let hasValues: Bool

            @_semantics("localization.interpolation_init")
            public init(literalCapacity: Int, interpolationCount: Int) {
                hasValues = interpolationCount > 0
                key.reserveCapacity(literalCapacity + 2 * interpolationCount)
            }

            @_semantics("localization.interpolation.appendLiteral")
            public mutating func appendLiteral(_ literal: String) {
                key += hasValues && literal.contains("%") ? literal.split(
                    separator: "%", omittingEmptySubsequences: false
                ).joined(separator: "%%") : literal
            }

            private mutating func add(_ storage: FormatArgument.Storage, _ specifier: String = "%@") {
                key += specifier
                arguments.append(FormatArgument(storage: storage))
            }

            @_semantics("localization.interpolation.appendInterpolation_@_specifier")
            public mutating func appendInterpolation(_ string: String) { add(.value(string)) }

            @_alwaysEmitIntoClient
            @_semantics("localization.interpolation.appendInterpolation_@_specifier")
            public mutating func appendInterpolation(_ substring: Substring) {
                self.appendInterpolation(String(substring))
            }

            @available(
                *,
                deprecated,
                message: "This type has no localized text; use String(describing:) or give a type that does."
            )
            @_alwaysEmitIntoClient
            @_semantics("localization.interpolation.appendInterpolation_@_specifier")
            public mutating func appendInterpolation<T>(_ object: T) {
                self.appendInterpolation(String(describing: object))
            }

            @_semantics("localization.interpolation.appendInterpolation_@_specifier")
            public mutating func appendInterpolation<Subject>(_ subject: Subject) where Subject : NSObject {
                add(.object(ObjectArgument(subject)))
            }

            @_transparent
            public mutating func appendInterpolation<T>(_ value: T) where T : _FormatSpecifiable {
                appendInterpolation(value, specifier: formatSpecifier(T.self))
            }

            @_semantics("localization.interpolation.appendInterpolation_param_specifier")
            public mutating func appendInterpolation<T>(_ value: T, specifier: String) where T : _FormatSpecifiable {
                add(.value(value._arg), specifier)
            }

            @_transparent
            public mutating func appendInterpolation(placeholder: String.LocalizationValue.Placeholder) {
                appendInterpolation(placeholder: placeholder, specifier: placeholderFormatSpecifier(placeholder))
            }

            @_semantics("localization.interpolation.appendInterpolation_param_specifier")
            public mutating func appendInterpolation(
                placeholder: String.LocalizationValue.Placeholder, specifier: String
            ) {
                add(.placeholder(placeholder), specifier)
            }

            @preconcurrency
            @_semantics("localization.interpolation.appendInterpolation_@_specifier")
            public mutating func appendInterpolation<T, F>(_ value: T, format: F)
            where T : Sendable, T == F.FormatInput, F : FormatStyle, F : Sendable, F.FormatOutput : StringProtocol {
                add(.stringFormat(PlainFormat(value: value, style: format)))
            }

            @preconcurrency
            @_semantics("localization.interpolation.appendInterpolation_@_specifier")
            public mutating func appendInterpolation<T, F>(_ value: T, format: F)
            where T : Sendable, T == F.FormatInput, F : FormatStyle, F : Sendable,
            F.FormatOutput : AttributedStringProtocol {
                add(.stringFormat(AttributedFormat(value: value, style: format)))
            }

            @_semantics("localization.interpolation.appendInterpolation_@_specifier")
            public mutating func appendInterpolation(
                _ attrStr: AttributedString, options: AttributedString.InterpolationOptions = []
            ) {
                add(.attrStr(attrStr, options))
            }

            @_alwaysEmitIntoClient
            @_semantics("localization.interpolation.appendInterpolation_@_specifier")
            public mutating func appendInterpolation(
                _ attributedSubstring: AttributedSubstring, options: AttributedString.InterpolationOptions = []
            ) {
                self.appendInterpolation(AttributedString(attributedSubstring), options: options)
            }

            @_semantics("localization.interpolation.appendInterpolation_@_specifier")
            public mutating func appendInterpolation<T>(_ value: T) where T : CustomLocalizedStringResourceConvertible {
                add(.localizedStringResource(value.localizedStringResource))
            }

            @_semantics("localization.interpolation.appendInterpolation_@_specifier")
            public mutating func appendInterpolation<C>(_ value: C, format: ListFormatStyle<StringStyle, [String]>)
            where C : Collection, C.Element : CustomLocalizedStringResourceConvertible {
                add(.stringFormat(ResourceList(resources: value.map(\.localizedStringResource), style: format)))
            }
        }
    }
}

extension String.LocalizationValue : Sendable {}
extension String.LocalizationValue.StringInterpolation : Sendable {}

/// A value with its format style, whatever their types are.
protocol FormattedArgument : Sendable {
    /// The value as text, in the given region unless the style has one of its own.
    func text(_ locale: Locale?) -> AttributedString
    func isEqual(_ other: any FormattedArgument) -> Bool
    /// The number, for words that follow it.
    var numericValue: Any { get }
}

private struct PlainFormat<Style : FormatStyle & Sendable> : FormattedArgument where Style.FormatInput : Sendable,
Style.FormatOutput : StringProtocol {
    let value: Style.FormatInput
    let style: Style

    var numericValue: Any { value }

    func text(_ locale: Locale?) -> AttributedString {
        AttributedString(String((locale.map { style.locale($0) } ?? style).format(value)))
    }

    func isEqual(_ other: any FormattedArgument) -> Bool {
        guard let other = other as? Self else { return false }
        return style == other.style && same(value, other.value)
    }
}

private struct AttributedFormat<Style : FormatStyle & Sendable> : FormattedArgument where Style.FormatInput : Sendable,
Style.FormatOutput : AttributedStringProtocol {
    let value: Style.FormatInput
    let style: Style

    var numericValue: Any { value }

    func text(_ locale: Locale?) -> AttributedString {
        let made = (locale.map { style.locale($0) } ?? style).format(value)
        return AttributedString(made[made.startIndex..<made.endIndex])
    }

    func isEqual(_ other: any FormattedArgument) -> Bool {
        guard let other = other as? Self else { return false }
        return style == other.style && same(value, other.value)
    }
}

private struct ResourceList : FormattedArgument {
    let resources: [LocalizedStringResource]
    let style: ListFormatStyle<StringStyle, [String]>

    var numericValue: Any { resources }

    func text(_ locale: Locale?) -> AttributedString {
        AttributedString((locale.map { style.locale($0) } ?? style).format(resources.map { String(localized: $0) }))
    }

    func isEqual(_ other: any FormattedArgument) -> Bool {
        guard let other = other as? Self else { return false }
        return style == other.style && resources == other.resources
    }
}

/// A formatted value that came from elsewhere as finished text.
private struct FinishedText : FormattedArgument, Equatable {
    let finished: String

    var numericValue: Any { finished }

    func text(_ locale: Locale?) -> AttributedString { AttributedString(finished) }

    func isEqual(_ other: any FormattedArgument) -> Bool { (other as? Self) == self }
}

/// An Objective-C object. Interpolated objects are values such as numbers and names, which don't change.
struct ObjectArgument : @unchecked Sendable, Equatable {
    let object: NSObject

    init(_ object: NSObject) { self.object = object }

    static func == (first: Self, second: Self) -> Bool { first.object.isEqual(second.object) }
}

private func same(_ first: Any, _ second: Any) -> Bool {
    guard let first = first as? any Equatable else { return false }
    func compare<Value : Equatable>(_ first: Value) -> Bool { first == second as? Value }
    return compare(first)
}

extension String.LocalizationValue {
    struct FormatArgument : Equatable, Sendable {
        enum Storage : Sendable {
            case value(any CVarArg & Sendable)
            case object(ObjectArgument)
            case stringFormat(any FormattedArgument)
            case attrStr(AttributedString, AttributedString.InterpolationOptions)
            case localizedStringResource(LocalizedStringResource)
            case placeholder(Placeholder)
        }

        var storage: Storage

        static func == (first: Self, second: Self) -> Bool {
            switch (first.storage, second.storage) {
            case (.value(let first), .value(let second)): same(first, second)
            case (.object(let first), .object(let second)): first == second
            case (.stringFormat(let first), .stringFormat(let second)): first.isEqual(second)
            case (.attrStr(let first, let kept), .attrStr(let second, let other)): first == second && kept == other
            case (.localizedStringResource(let first), .localizedStringResource(let second)): first == second
            case (.placeholder(let first), .placeholder(let second)): first == second
            default: false
            }
        }

        /// The value as something a format call takes. `replacement` fills a place that was left open.
        func argument(_ locale: Locale?, replacement: (any CVarArg)?) -> any CVarArg {
            switch storage {
            case .value(let value): value
            case .object(let value): value.object
            case .stringFormat(let value): String(value.text(locale).characters)
            case .attrStr(let text, _): String(text.characters)
            case .localizedStringResource(var resource):
                {
                    if let locale { resource.locale = locale }
                    return String(localized: resource)
                }()
            case .placeholder(let place): replacement ?? place.emptyValue
            }
        }

        /// The value as text with attributes, for the places that take whole texts.
        func attributedText(_ locale: Locale?) -> (AttributedString, AttributedString.InterpolationOptions)? {
            switch storage {
            case .attrStr(let text, let options): (text, options)
            case .stringFormat(let value): (value.text(locale), [])
            case .localizedStringResource(var resource):
                {
                    if let locale { resource.locale = locale }
                    return (AttributedString(localized: resource), [])
                }()
            default: nil
            }
        }

        /// What the value is, for the attributes `localizedNumericArgument` and its neighbors.
        var plainValue: Any? {
            switch storage {
            case .value(let value): value
            case .stringFormat(let value): value.numericValue
            case .object(let value): (value.object as? NSNumber).map { $0.doubleValue }
            default: nil
            }
        }
    }
}

extension String.LocalizationValue.Placeholder {
    var emptyValue: any CVarArg {
        switch self {
        case .int: Int64(0)
        case .uint: UInt64(0)
        case .float: Float(0)
        case .double: Double(0)
        case .object: "(null)"
        }
    }
}

extension String.LocalizationValue : Codable {
    private enum CodingKeys : String, CodingKey {
        case key, arguments
    }

    public func encode(to encoder: Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(key, forKey: .key)
        try values.encode(arguments, forKey: .arguments)
    }

    public init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        key = try values.decode(String.self, forKey: .key)
        arguments = try values.decode([FormatArgument].self, forKey: .arguments)
    }
}

extension String.LocalizationValue.FormatArgument : Codable {
    private enum Kind : String, CodingKey {
        case string, int64, uint64, int32, uint32, float, double, cgfloat, attributedString, placeholder,
        localizedStringResource
        case formattedInt, formattedUInt, formattedFloat, formattedDecimal, formattedDate, formattedDateInterval
    }

    private enum Part : String, CodingKey {
        case _0, _1, options, format
    }

    /// The styles of one number type that keep their settings when sent.
    private enum NumberStyle<Plain : Codable, Percent : Codable, Currency : Codable> : Codable {
        case number(Plain)
        case percent(Percent)
        case currency(Currency)
    }

    private enum DateStyle : Codable {
        case formatted(Date.FormatStyle)
        case iso8601(Date.ISO8601FormatStyle)
        case relative(Date.RelativeFormatStyle)
        case verbatim(Date.VerbatimFormatStyle)
    }

    private typealias IntegerStyle<Value : BinaryInteger> =
        NumberStyle<IntegerFormatStyle<Value>, IntegerFormatStyle<Value>.Percent, IntegerFormatStyle<Value>.Currency>
    private typealias FloatStyle =
        NumberStyle<FloatingPointFormatStyle<Double>, FloatingPointFormatStyle<Double>.Percent,
        FloatingPointFormatStyle<Double>.Currency>
    private typealias DecimalStyle = NumberStyle<Decimal.FormatStyle, Decimal.FormatStyle.Percent,
    Decimal.FormatStyle.Currency>

    func encode(to encoder: Encoder) throws {
        var kinds = encoder.container(keyedBy: Kind.self)
        func write(_ value: some Encodable, _ kind: Kind) throws {
            var parts = kinds.nestedContainer(keyedBy: Part.self, forKey: kind)
            try parts.encode(value, forKey: ._0)
        }
        func write(_ value: some Encodable, _ style: some Encodable, _ kind: Kind) throws {
            var parts = kinds.nestedContainer(keyedBy: Part.self, forKey: kind)
            try parts.encode(value, forKey: ._0)
            if Style.isWrapped(kind.rawValue) {
                var outer = parts.nestedContainer(keyedBy: Part.self, forKey: ._1)
                try outer.encode(style, forKey: .format)
            } else {
                try parts.encode(style, forKey: ._1)
            }
        }
        switch storage {
        case .value(let value):
            switch value {
            case let value as String: try write(value, .string)
            case let value as Int64: try write(value, .int64)
            case let value as UInt64: try write(value, .uint64)
            case let value as Int32: try write(value, .int32)
            case let value as UInt32: try write(value, .uint32)
            case let value as Float: try write(value, .float)
            case let value as Double: try write(value, .double)
            case let value as CGFloat: try write(value, .cgfloat)
            default: try write(String(describing: value), .string)
            }
        case .object(let value):
            if let number = value.object as? NSNumber {
                if CFNumberIsFloatType(number) { try write(number.doubleValue, .double) } else {
                    try write(number.int32Value, .int32)
                }
            } else {
                try write(value.object.description, .string)
            }
        case .stringFormat(let value):
            switch value {
            case let made as PlainFormat<IntegerFormatStyle<Int>>: try write(
                made.value, IntegerStyle<Int>.number(made.style), .formattedInt
            )
            case let made as PlainFormat<IntegerFormatStyle<Int>.Percent>: try write(
                made.value, IntegerStyle<Int>.percent(made.style), .formattedInt
            )
            case let made as PlainFormat<IntegerFormatStyle<Int>.Currency>: try write(
                made.value, IntegerStyle<Int>.currency(made.style), .formattedInt
            )
            case let made as PlainFormat<FloatingPointFormatStyle<Double>>: try write(
                made.value, FloatStyle.number(made.style), .formattedFloat
            )
            case let made as PlainFormat<FloatingPointFormatStyle<Double>.Percent>: try write(
                made.value, FloatStyle.percent(made.style), .formattedFloat
            )
            case let made as PlainFormat<FloatingPointFormatStyle<Double>.Currency>: try write(
                made.value, FloatStyle.currency(made.style), .formattedFloat
            )
            case let made as PlainFormat<Decimal.FormatStyle>: try write(
                made.value, DecimalStyle.number(made.style), .formattedDecimal
            )
            case let made as PlainFormat<Decimal.FormatStyle.Percent>: try write(
                made.value, DecimalStyle.percent(made.style), .formattedDecimal
            )
            case let made as PlainFormat<Decimal.FormatStyle.Currency>: try write(
                made.value, DecimalStyle.currency(made.style), .formattedDecimal
            )
            case let made as PlainFormat<Date.FormatStyle>: try write(
                made.value, DateStyle.formatted(made.style), .formattedDate
            )
            case let made as PlainFormat<Date.ISO8601FormatStyle>: try write(
                made.value, DateStyle.iso8601(made.style), .formattedDate
            )
            case let made as PlainFormat<Date.RelativeFormatStyle>: try write(
                made.value, DateStyle.relative(made.style), .formattedDate
            )
            case let made as PlainFormat<Date.VerbatimFormatStyle>: try write(
                made.value, DateStyle.verbatim(made.style), .formattedDate
            )
            case let made as PlainFormat<Date.IntervalFormatStyle>: try write(
                made.value, made.style, .formattedDateInterval
            )
            default: try write(String(value.text(nil).characters), .string)
            }
        case .attrStr(let text, let options):
            var parts = kinds.nestedContainer(keyedBy: Part.self, forKey: .attributedString)
            try parts.encode(text, forKey: ._0)
            try parts.encode(options.rawValue, forKey: .options)
        case .localizedStringResource(let resource): try write(resource, .localizedStringResource)
        case .placeholder(let place): try write(place, .placeholder)
        }
    }

    init(from decoder: Decoder) throws {
        let kinds = try decoder.container(keyedBy: Kind.self)
        guard let kind = kinds.allKeys.first else {
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "A localized value has no kind.")
            )
        }
        let parts = try kinds.nestedContainer(keyedBy: Part.self, forKey: kind)
        func read<Value : Decodable>(_ type: Value.Type) throws -> Value { try parts.decode(type, forKey: ._0) }
        func style<Value : Decodable>(_ type: Value.Type) throws -> Value {
            guard Style.isWrapped(kind.rawValue) else { return try parts.decode(type, forKey: ._1) }
            return try parts.nestedContainer(keyedBy: Part.self, forKey: ._1).decode(type, forKey: .format)
        }
        func formatted<Made : FormatStyle & Sendable>(_ value: Made.FormatInput, _ style: Made) -> Storage
        where Made.FormatInput : Sendable, Made.FormatOutput == String {
            .stringFormat(PlainFormat(value: value, style: style))
        }
        switch kind {
        case .string: storage = .value(try read(String.self))
        case .int64: storage = .value(try read(Int64.self))
        case .uint64: storage = .value(try read(UInt64.self))
        case .int32: storage = .value(try read(Int32.self))
        case .uint32: storage = .value(try read(UInt32.self))
        case .float: storage = .value(try read(Float.self))
        case .double: storage = .value(try read(Double.self))
        case .cgfloat: storage = .value(try read(CGFloat.self))
        case .attributedString:
            storage = .attrStr(
                try read(AttributedString.self), .init(rawValue: try parts.decode(UInt.self, forKey: .options))
            )
        case .placeholder: storage = .placeholder(try read(String.LocalizationValue.Placeholder.self))
        case .localizedStringResource: storage = .localizedStringResource(try read(LocalizedStringResource.self))
        case .formattedInt:
            let value = try read(Int.self)
            switch try style(IntegerStyle<Int>.self) {
            case .number(let style): storage = formatted(value, style)
            case .percent(let style): storage = formatted(value, style)
            case .currency(let style): storage = formatted(value, style)
            }
        case .formattedUInt:
            let value = try read(UInt.self)
            switch try style(IntegerStyle<UInt>.self) {
            case .number(let style): storage = formatted(value, style)
            case .percent(let style): storage = formatted(value, style)
            case .currency(let style): storage = formatted(value, style)
            }
        case .formattedFloat:
            let value = try read(Double.self)
            switch try style(FloatStyle.self) {
            case .number(let style): storage = formatted(value, style)
            case .percent(let style): storage = formatted(value, style)
            case .currency(let style): storage = formatted(value, style)
            }
        case .formattedDecimal:
            let value = try read(Decimal.self)
            switch try style(DecimalStyle.self) {
            case .number(let style): storage = formatted(value, style)
            case .percent(let style): storage = formatted(value, style)
            case .currency(let style): storage = formatted(value, style)
            }
        case .formattedDate:
            let value = try read(Date.self)
            switch try style(DateStyle.self) {
            case .formatted(let style): storage = formatted(value, style)
            case .iso8601(let style): storage = formatted(value, style)
            case .relative(let style): storage = formatted(value, style)
            case .verbatim(let style): storage = formatted(value, style)
            }
        case .formattedDateInterval: storage = formatted(
            try read(Range<Date>.self), try style(Date.IntervalFormatStyle.self)
        )
        }
    }

    /// Which kinds keep their style one level deeper.
    private enum Style {
        static func isWrapped(_ kind: String) -> Bool { kind != "formattedDateInterval" }
    }
}

/// A value that has a format code, such as "%lld".
@preconcurrency
public protocol _FormatSpecifiable : Equatable, Sendable {
    associatedtype _Arg : CVarArg, Sendable
    var _arg: _Arg { get }
}

extension Int : _FormatSpecifiable {
    public var _arg: Int64 { Int64(self) }
}

extension Int8 : _FormatSpecifiable {
    public var _arg: Int32 { Int32(self) }
}

extension Int16 : _FormatSpecifiable {
    public var _arg: Int32 { Int32(self) }
}

extension Int32 : _FormatSpecifiable {
    public var _arg: Int32 { self }
}

extension Int64 : _FormatSpecifiable {
    public var _arg: Int64 { self }
}

extension UInt : _FormatSpecifiable {
    public var _arg: UInt64 { UInt64(self) }
}

extension UInt8 : _FormatSpecifiable {
    public var _arg: UInt32 { UInt32(self) }
}

extension UInt16 : _FormatSpecifiable {
    public var _arg: UInt32 { UInt32(self) }
}

extension UInt32 : _FormatSpecifiable {
    public var _arg: UInt32 { self }
}

extension UInt64 : _FormatSpecifiable {
    public var _arg: UInt64 { self }
}

extension Float : _FormatSpecifiable {
    public var _arg: Float { self }
}

extension Double : _FormatSpecifiable {
    public var _arg: Double { self }
}

extension CGFloat : _FormatSpecifiable {
    public var _arg: CGFloat { self }
}

/// The format code of a number type. It is compiled into apps, which look their keys up with it.
@_semantics("constant_evaluable")
@_alwaysEmitIntoClient
internal func formatSpecifier<T>(_ type: T.Type) -> String {
    switch type {
    case is Int.Type, is Int64.Type: return "%lld"
    case is Int8.Type, is Int16.Type, is Int32.Type: return "%d"
    case is UInt.Type, is UInt64.Type: return "%llu"
    case is UInt8.Type, is UInt16.Type, is UInt32.Type: return "%u"
    case is Float.Type: return "%f"
    case is Double.Type, is CGFloat.Type: return "%lf"
    default: return "%@"
    }
}

/// The format code of a place that is filled later.
@_semantics("constant_evaluable")
@_alwaysEmitIntoClient
internal func placeholderFormatSpecifier(_ placeholder: String.LocalizationValue.Placeholder) -> String {
    switch placeholder {
    case .int: return "%lld"
    case .uint: return "%llu"
    case .float: return "%f"
    case .double: return "%lf"
    default: return "%@"
    }
}
