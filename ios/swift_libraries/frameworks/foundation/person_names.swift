// People's names as text and back: `name.formatted(.name(style: .short))`, marked text, and reading a name.
//
// Used by: games and apps, through PersonNameComponents.
// Uses: PersonNameComponentsFormatter of the iPhone layer, which knows the order of the parts in each language.
// Main parts, in order: the easy ways to make a name, FormatStyle, AttributedStyle, ParseStrategy, and their short
// names.

extension PersonNameComponents {
    public init(
        namePrefix: String? = nil, givenName: String? = nil, middleName: String? = nil, familyName: String? = nil,
        nameSuffix: String? = nil,
        nickname: String? = nil, phoneticRepresentation: PersonNameComponents? = nil
    ) {
        self.init()
        self.namePrefix = namePrefix
        self.givenName = givenName
        self.middleName = middleName
        self.familyName = familyName
        self.nameSuffix = nameSuffix
        self.nickname = nickname
        self.phoneticRepresentation = phoneticRepresentation
    }

    public init<S>(
        _ value: S.ParseInput, strategy: S
    ) throws where S : Foundation.ParseStrategy, S.ParseOutput == PersonNameComponents {
        self = try strategy.parse(value)
    }

    public init(_ value: String) throws {
        self = try ParseStrategy().parse(value)
    }

    public func formatted<S>(_ style: S) -> S.FormatOutput where S : Foundation.FormatStyle,
    S.FormatInput == PersonNameComponents {
        style.format(self)
    }

    public func formatted() -> String { FormatStyle().format(self) }

    /// Turns a name into text.
    public struct FormatStyle : Foundation.FormatStyle, Sendable {
        public enum Style : Int, Codable, Hashable, Sendable {
            case short = 1
            case medium
            case long
            case abbreviated
        }

        public var style: Style
        public var locale: Locale

        public var attributed: AttributedStyle { AttributedStyle(style: style, locale: locale) }

        public init(style: Style = .medium, locale: Locale = .autoupdatingCurrent) {
            self.style = style
            self.locale = locale
        }

        public func locale(_ locale: Locale) -> FormatStyle {
            var style = self
            style.locale = locale
            return style
        }

        public func format(_ value: PersonNameComponents) -> String {
            formatter.string(from: value)
        }

        fileprivate var formatter: PersonNameComponentsFormatter {
            let formatter = PersonNameComponentsFormatter()
            formatter.style = switch style {
            case .short: .short
            case .medium: .medium
            case .long: .long
            case .abbreviated: .abbreviated
            }
            formatter.locale = locale
            return formatter
        }
    }

    /// Turns a name into text whose pieces say which part of the name they are.
    public struct AttributedStyle : Foundation.FormatStyle, Sendable {
        public var style: FormatStyle.Style
        public var locale: Locale

        public init(style: FormatStyle.Style = .medium, locale: Locale = .autoupdatingCurrent) {
            self.style = style
            self.locale = locale
        }

        public func locale(_ locale: Locale) -> AttributedStyle {
            var style = self
            style.locale = locale
            return style
        }

        public func format(_ value: PersonNameComponents) -> AttributedString {
            let formatter = FormatStyle(style: style, locale: locale).formatter
            var whole = AttributedString()
            let marked = formatter.annotatedString(from: value)
            marked.enumerateAttribute(
                .init("NSPersonNameComponentKey"), in: NSRange(location: 0, length: marked.length)
            ) { part, range, _ in
                var piece = AttributedString(marked.attributedSubstring(from: range).string)
                piece.personNameComponent = (part as? String).flatMap {
                    AttributeScopes.FoundationAttributes.PersonNameComponentAttribute.Component(rawValue: $0)
                }
                whole.append(piece)
            }
            return whole
        }
    }

    /// Finds the parts of a name in text.
    public struct ParseStrategy : Foundation.ParseStrategy, Sendable {
        enum ParseError : Error {
            case unknown
            case noName
        }

        public init() {}

        public func parse(_ value: String) throws -> PersonNameComponents {
            guard var name = PersonNameComponentsFormatter().personNameComponents(from: value) else {
                throw ParseError.noName
            }
            // Read this way, the first two first names make the given name together; the formatter
            // itself only keeps usual pairs together. A nickname in quotation marks stays apart.
            if let given = name.givenName, !given.contains(" "), let middle = name.middleName {
                var rest = middle.split(separator: " ")
                if let second = rest.first, !second.hasPrefix("\""), !second.hasPrefix("“") {
                    name.givenName = given + " " + String(second)
                    rest.removeFirst()
                    name.middleName = rest.isEmpty ? nil : rest.joined(separator: " ")
                }
            }
            return name
        }
    }
}

extension PersonNameComponents.FormatStyle : ParseableFormatStyle {
    public var parseStrategy: PersonNameComponents.ParseStrategy { .init() }
}

extension FormatStyle where Self == PersonNameComponents.FormatStyle {
    @_disfavoredOverload
    public static func name(style: PersonNameComponents.FormatStyle.Style) -> Self { Self(style: style) }
}

extension ParseableFormatStyle where Self == PersonNameComponents.FormatStyle {
    public static func name(style: PersonNameComponents.FormatStyle.Style) -> Self { Self(style: style) }
}

extension ParseStrategy where Self == PersonNameComponents.ParseStrategy {
    public static var name: PersonNameComponents.ParseStrategy { .init() }
}
