// Localized keys keep the format and its arguments until the text is shown.
//
// Used by Text and the views that take a title.
// Uses Bundle to look up strings and Text to preserve styles in inserted words.
//
// Main parts, in order: format arguments, localized storage, and simple Markdown.

import Foundation

public protocol _FormatSpecifiable: Equatable {
    associatedtype _Arg: CVarArg
    var _arg: _Arg { get }
    var _specifier: String { get }
}

@frozen
public struct LocalizedStringKey: Equatable, ExpressibleByStringInterpolation {
    internal var key: String
    internal var hasFormatting: Bool = false
    private var arguments: [FormatArgument]

    public init(_ value: String) { (key, arguments) = (value, []) }
    @_semantics("swiftui.localized_string_key.init_literal")
    public init(stringLiteral value: String) { self.init(value) }
    @_semantics("swiftui.localized_string_key.init_interpolation")
    public init(stringInterpolation: StringInterpolation) {
        key = stringInterpolation.key
        arguments = stringInterpolation.arguments
        hasFormatting = !arguments.isEmpty
    }

    @usableFromInline
    internal struct FormatArgument: Equatable {
        var text: Text?
        var value: (any CVarArg)?
        var identity: String

        @usableFromInline
        internal static func == (lhs: Self, rhs: Self) -> Bool {
            lhs.text == rhs.text && lhs.identity == rhs.identity
        }
    }

    public struct StringInterpolation: StringInterpolationProtocol {
        fileprivate var key = ""
        fileprivate var arguments: [FormatArgument] = []

        public init(literalCapacity: Int, interpolationCount: Int) {
            key.reserveCapacity(literalCapacity)
            arguments.reserveCapacity(interpolationCount)
        }
        public mutating func appendLiteral(_ literal: String) {
            key += literal.replacingOccurrences(of: "%", with: "%%")
        }
        public mutating func appendInterpolation(_ string: String) {
            key += "%@"
            arguments.append(FormatArgument(text: Text(verbatim: string), value: nil, identity: ""))
        }
        public mutating func appendInterpolation(_ substring: Substring) { appendInterpolation(String(substring)) }
        public mutating func appendInterpolation(_ text: Text) {
            key += "%@"
            arguments.append(FormatArgument(text: text, value: nil, identity: ""))
        }
        public mutating func appendInterpolation<Value: _FormatSpecifiable>(_ value: Value) {
            appendInterpolation(value, specifier: value._specifier)
        }
        public mutating func appendInterpolation<Value: _FormatSpecifiable>(_ value: Value, specifier: String) {
            key += specifier
            arguments.append(FormatArgument(text: nil, value: value._arg, identity: String(describing: value)))
        }
        public mutating func appendInterpolation<Subject: NSObject>(_ subject: Subject, formatter: Formatter? = nil) {
            appendInterpolation(formatter?.string(for: subject) ?? subject.description)
        }
        public mutating func appendInterpolation<Subject: ReferenceConvertible>(
            _ subject: Subject, formatter: Formatter? = nil
        ) {
            appendInterpolation(formatter?.string(for: subject._bridgeToObjectiveC()) ?? String(describing: subject))
        }
        @usableFromInline
        internal mutating func appendInterpolation<Content: View>(_ view: Content) {
            if let text = view as? Text {
                appendInterpolation(text)
            } else {
                appendInterpolation(String(describing: view))
            }
        }
        @_disfavoredOverload
        public mutating func appendInterpolation<Value>(_ value: Value) {
            appendInterpolation(String(describing: value))
        }
    }

    func resolve(
        _ environment: EnvironmentValues, _ style: TextRunStyle, _ now: Date, _ bundle: Bundle, _ table: String?
    ) -> NSAttributedString {
        let language = environment.locale.identifier.replacingOccurrences(of: "_", with: "-")
        let languageOnly = language.split(separator: "-").first.map(String.init)
        let localized =
            [language, languageOnly].compactMap { name in
                name.flatMap { bundle.path(forResource: $0, ofType: "lproj") }.flatMap { Bundle(path: $0) }
            }.first ?? bundle
        let localizedFormat = localized.localizedString(forKey: key, value: key, table: table)
        let format = fittingLocalizedWords(localizedFormat, environment.textVariantWidth)
        guard hasFormatting else { return Self.markdown(format).runs(environment, style, now) }
        let markers = arguments.indices.map { "\u{E000}\($0)\u{E001}" }
        let replacements = arguments.enumerated().map { position, argument -> any CVarArg in
            if let value = argument.value { return value }
            return markers[position]
        }
        let words = String(format: format, locale: environment.locale, arguments: replacements)
        let answer = NSMutableAttributedString(attributedString: Self.markdown(words).runs(environment, style, now))
        for (position, argument) in arguments.enumerated() {
            guard let text = argument.text else { continue }
            let marker = markers[position]
            let matches = NSRegularExpression.escapedPattern(for: marker)
            guard let expression = try? NSRegularExpression(pattern: matches) else { continue }
            let range = NSRange(location: 0, length: answer.length)
            for match in expression.matches(in: answer.string, range: range).reversed() {
                answer.replaceCharacters(in: match.range, with: text.runs(environment, style, now))
            }
        }
        return answer
    }

    var changesWithTime: Bool { arguments.contains { $0.text?.changesWithTime == true } }

    fileprivate static func markdown(_ words: String) -> Text {
        let pattern = #"(?<!\\)(\*\*|__|\*|_|`)([^\n]+?)\1"#
        guard let expression = try? NSRegularExpression(pattern: pattern) else { return Text(verbatim: words) }
        let source = words as NSString
        let matches = expression.matches(in: words, range: NSRange(location: 0, length: source.length))
        var answer = Text(verbatim: "")
        var position = 0
        for match in matches {
            let prefix = source.substring(with: NSRange(location: position, length: match.range.location - position))
            answer = answer + Text(verbatim: prefix)
            let mark = source.substring(with: match.range(at: 1))
            let content = source.substring(with: match.range(at: 2))
            switch mark {
            case "**", "__": answer = answer + markdown(content).bold()
            case "`": answer = answer + Text(verbatim: content).monospaced()
            default: answer = answer + markdown(content).italic()
            }
            position = NSMaxRange(match.range)
        }
        return answer + Text(verbatim: source.substring(from: position))
    }
}

private final class LocalizedText: AnyTextStorage {
    let key: LocalizedStringKey
    let table: String?
    let bundle: Bundle?
    init(_ key: LocalizedStringKey, _ table: String?, _ bundle: Bundle?) {
        (self.key, self.table, self.bundle) = (key, table, bundle)
    }
    override var debugDescription: String { key.key }
    override var localizationInfo: _LocalizationInfo {
        .localized(key: key.key, tableName: table, bundle: bundle, hasFormatting: key.hasFormatting)
    }
    override var changesWithTime: Bool { key.changesWithTime }

    override func matches(_ other: AnyTextStorage) -> Bool {
        guard let other = other as? LocalizedText else { return false }
        return key == other.key && table == other.table && bundle == other.bundle
    }
    override func runs(_ environment: EnvironmentValues, _ style: TextRunStyle, _ now: Date) -> NSAttributedString {
        key.resolve(environment, style, now, bundle ?? .main, table)
    }
}

extension Text {
    @_semantics("swiftui.init_with_localization")
    public init(
        _ key: LocalizedStringKey, tableName: String? = nil, bundle: Bundle? = nil, comment: StaticString? = nil
    ) {
        self.init(storage: LocalizedText(key, tableName, bundle))
    }
    public init<Subject: NSObject>(_ subject: Subject, formatter: Formatter) {
        self.init(verbatim: formatter.string(for: subject) ?? subject.description)
    }
    public init<Subject: ReferenceConvertible>(_ subject: Subject, formatter: Formatter) {
        self.init(verbatim: formatter.string(for: subject._bridgeToObjectiveC()) ?? String(describing: subject))
    }
    public func _resolveText(in environment: EnvironmentValues) -> String {
        runs(environment, TextRunStyle(environment), Date()).string
    }
}

public enum _LocalizationInfo: Equatable {
    case none
    case verbatim(String)
    case localized(key: String, tableName: String? = nil, bundle: Bundle? = nil, hasFormatting: Bool = false)
}

private func fittingLocalizedWords(_ words: String, _ width: Int?) -> String {
    guard let width else { return words }
    return (words as NSString).variantFittingPresentationWidth(width)
}

private final class LocalizedResourceText: AnyTextStorage {
    let resource: LocalizedStringResource
    init(_ resource: LocalizedStringResource) { self.resource = resource }

    override var debugDescription: String { resource.key }
    override var localizationInfo: _LocalizationInfo {
        let bundle: Bundle?
        switch resource.bundle {
        case .main: bundle = nil
        case let .forClass(type): bundle = Bundle(for: type)
        case let .atURL(url): bundle = Bundle(url: url)
        @unknown default: bundle = nil
        }
        return .localized(key: resource.key, tableName: resource.table, bundle: bundle,
                          hasFormatting: resource.key.contains("%"))
    }

    override func matches(_ other: AnyTextStorage) -> Bool {
        resource == (other as? LocalizedResourceText)?.resource
    }

    override func runs(_ environment: EnvironmentValues, _ style: TextRunStyle, _ now: Date) -> NSAttributedString {
        var localized = resource
        localized.locale = environment.locale
        let words = fittingLocalizedWords(String(localized: localized), environment.textVariantWidth)
        return LocalizedStringKey.markdown(words).runs(environment, style, now)
    }
}

extension Text {
    public init(_ resource: LocalizedStringResource) { self.init(storage: LocalizedResourceText(resource)) }

    public var _localizationInfo: _LocalizationInfo {
        switch storage {
        case let .verbatim(string): return .verbatim(string)
        case let .anyTextStorage(box): return box.localizationInfo
        }
    }
}
