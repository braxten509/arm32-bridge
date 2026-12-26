// Keeps the value and formatter together until the words are drawn.
//
// Used by Text and interpolation in localized strings.
// Uses the view locale and the current date from each update.
//
// Main parts, in order: format storage, Text initializers, and interpolation.

import Foundation

private final class FormattedText<Style: FormatStyle>: AnyTextStorage {
    let format: Style
    let input: (Date) -> Style.FormatInput
    let equalsInput: ((FormattedText<Style>) -> Bool)?
    let attributed: (Style.FormatOutput) -> AttributedString

    init(
        _ format: Style, input: @escaping (Date) -> Style.FormatInput,
        equalsInput: ((FormattedText<Style>) -> Bool)?,
        attributed: @escaping (Style.FormatOutput) -> AttributedString
    ) {
        self.format = format
        self.input = input
        self.equalsInput = equalsInput
        self.attributed = attributed
    }

    override var changesWithTime: Bool { equalsInput == nil }

    override func matches(_ other: AnyTextStorage) -> Bool {
        if self === other { return true }
        guard let other = other as? FormattedText<Style>, format == other.format else { return false }
        return equalsInput?(other) ?? false
    }

    override func runs(_ environment: EnvironmentValues, _ style: TextRunStyle, _ now: Date) -> NSAttributedString {
        var localized = format.locale(environment.locale)
        if let date = localized as? SystemFormatStyle.DateOffset {
            localized = date.calendar(environment.calendar) as? Style ?? localized
        } else if let date = localized as? SystemFormatStyle.DateReference {
            localized = date.calendar(environment.calendar) as? Style ?? localized
        }
        return attributedRuns(attributed(localized.format(input(now))), environment, style, now)
    }
}

private extension Text {
    init<Style: FormatStyle>(
        storing input: Style.FormatInput, format: Style, attributed: @escaping (Style.FormatOutput) -> AttributedString
    ) where Style.FormatInput: Equatable {
        self.init(storage: FormattedText(
            format, input: { _ in input }, equalsInput: { $0.input(.distantPast) == input }, attributed: attributed))
    }
}

extension Text {
    public init<F: FormatStyle>(_ input: F.FormatInput, format: F)
    where F.FormatInput: Equatable, F.FormatOutput == String {
        self.init(storing: input, format: format, attributed: { AttributedString($0) })
    }

    public init<F: FormatStyle>(_ input: F.FormatInput, format: F)
    where F.FormatInput: Equatable, F.FormatOutput == AttributedString {
        self.init(storing: input, format: format, attributed: { $0 })
    }

    public init<V, F: DiscreteFormatStyle>(_ source: TimeDataSource<V>, format: F)
    where V == F.FormatInput, F.FormatOutput == String {
        self.init(storage: FormattedText(
            format, input: source.value, equalsInput: nil, attributed: { AttributedString($0) }))
    }

    public init<V, F: DiscreteFormatStyle>(_ source: TimeDataSource<V>, format: F)
    where V == F.FormatInput, F.FormatOutput == AttributedString {
        self.init(storage: FormattedText(format, input: source.value, equalsInput: nil, attributed: { $0 }))
    }
}

extension LocalizedStringKey.StringInterpolation {
    public mutating func appendInterpolation<F: FormatStyle>(_ input: F.FormatInput, format: F)
    where F.FormatInput: Equatable, F.FormatOutput == String {
        appendInterpolation(Text(input, format: format))
    }

    public mutating func appendInterpolation<F: FormatStyle>(_ input: F.FormatInput, format: F)
    where F.FormatInput: Equatable, F.FormatOutput == AttributedString {
        appendInterpolation(Text(input, format: format))
    }

    public mutating func appendInterpolation<V, F: DiscreteFormatStyle>(_ source: TimeDataSource<V>, format: F)
    where V == F.FormatInput, F.FormatOutput == String {
        appendInterpolation(Text(source, format: format))
    }

    public mutating func appendInterpolation<V, F: DiscreteFormatStyle>(_ source: TimeDataSource<V>, format: F)
    where V == F.FormatInput, F.FormatOutput == AttributedString {
        appendInterpolation(Text(source, format: format))
    }

    public mutating func appendInterpolation(_ attributedString: AttributedString) {
        appendInterpolation(Text(attributedString))
    }

    public mutating func appendInterpolation(_ resource: LocalizedStringResource) {
        appendInterpolation(Text(resource))
    }
}
