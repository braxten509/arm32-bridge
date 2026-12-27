// Localized text: looking a key up in an app's language files and putting the values into it.
//
// Used by: apps with `String(localized:)`, `AttributedString(localized:)` and LocalizedStringResource, and the
// toolkit's `Text`.
// Uses: Bundle for the language files, the Markdown reader and the word forms for attributed text.
// Main parts, in order: LocalizedStringResource, the options of attributed text, the shared lookup, plain text with
//   values, attributed text with values, and the initializers of String and AttributedString.

/// A localized text that is looked up later, maybe by another program.
public struct LocalizedStringResource : Equatable, Codable, CustomLocalizedStringResourceConvertible,
ExpressibleByStringInterpolation {
    public let key: String
    public let defaultValue: String.LocalizationValue
    public let table: String?
    public var locale: Locale
    let _bundleURL: URL
    let _sandboxExtensionToken: String?

    public var bundle: BundleDescription { _bundleURL == Bundle.main.bundleURL ? .main : .atURL(_bundleURL) }

    /// Where the language files are.
    public enum BundleDescription : Sendable {
        case main
        case forClass(AnyClass)
        case atURL(URL)

        fileprivate var url: URL {
            switch self {
            case .main: Bundle.main.bundleURL
            case .forClass(let type): Bundle(for: type).bundleURL
            case .atURL(let url): url
            }
        }
    }

    private init(
        key: String, value: String.LocalizationValue, table: String?, locale: Locale, bundle: BundleDescription
    ) {
        self.key = key
        defaultValue = value
        self.table = table
        self.locale = locale
        _bundleURL = bundle.url
        _sandboxExtensionToken = nil
    }

    @_semantics("string.init_localized")
    public init(
        _ keyAndValue: String.LocalizationValue, table: String? = nil, locale: Locale = .current,
        bundle: LocalizedStringResource.BundleDescription = .main, comment: StaticString? = nil
    ) {
        self.init(key: keyAndValue.key, value: keyAndValue, table: table, locale: locale, bundle: bundle)
    }

    @_semantics("string.init_localized")
    public init(
        _ key: StaticString, defaultValue: String.LocalizationValue, table: String? = nil, locale: Locale = .current,
        bundle: LocalizedStringResource.BundleDescription = .main, comment: StaticString? = nil
    ) {
        self.init(key: key.description, value: defaultValue, table: table, locale: locale, bundle: bundle)
    }

    @_alwaysEmitIntoClient
    @_disfavoredOverload
    @_semantics("string.init_localized")
    public init(
        _ keyAndValue: String.LocalizationValue, table: String? = nil, locale: Locale = .current, bundle: Bundle,
        comment: StaticString? = nil
    ) {
        self.init(keyAndValue, table: table, locale: locale, bundle: .atURL(bundle.bundleURL), comment: comment)
    }

    @_alwaysEmitIntoClient
    @_disfavoredOverload
    @_semantics("string.init_localized")
    public init(
        _ key: StaticString, defaultValue: String.LocalizationValue, table: String? = nil, locale: Locale = .current,
        bundle: Bundle,
        comment: StaticString? = nil
    ) {
        self.init(
            key,
            defaultValue: defaultValue,
            table: table,
            locale: locale,
            bundle: .atURL(bundle.bundleURL),
            comment: comment
        )
    }

    @_semantics("localization_key.init_literal")
    public init(stringLiteral value: String) { self.init(String.LocalizationValue(value)) }

    @_semantics("localization_key.init_interpolation")
    public init(stringInterpolation: String.LocalizationValue.StringInterpolation) {
        self.init(String.LocalizationValue(stringInterpolation: stringInterpolation))
    }

    public var localizedStringResource: LocalizedStringResource { self }

    private enum CodingKeys : String, CodingKey {
        case key, defaultValue, table, locale, bundleURL, sandboxExtensionToken
    }

    public func encode(to encoder: Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(key, forKey: .key)
        try values.encode(defaultValue, forKey: .defaultValue)
        try values.encodeIfPresent(table, forKey: .table)
        try values.encode(locale, forKey: .locale)
        try values.encode(_bundleURL, forKey: .bundleURL)
        try values.encodeIfPresent(_sandboxExtensionToken, forKey: .sandboxExtensionToken)
    }

    public init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        key = try values.decode(String.self, forKey: .key)
        defaultValue = try values.decode(String.LocalizationValue.self, forKey: .defaultValue)
        table = try values.decodeIfPresent(String.self, forKey: .table)
        locale = try values.decode(Locale.self, forKey: .locale)
        _bundleURL = try values.decode(URL.self, forKey: .bundleURL)
        _sandboxExtensionToken = try values.decodeIfPresent(String.self, forKey: .sandboxExtensionToken)
    }

    public static func == (first: LocalizedStringResource, second: LocalizedStringResource) -> Bool {
        first.key == second.key && first.defaultValue == second.defaultValue && first.table == second.table
            && first.locale == second.locale && first._bundleURL == second._bundleURL
    }
}

extension LocalizedStringResource : Sendable {}

/// A value that has a localized text of its own.
public protocol CustomLocalizedStringResourceConvertible {
    var localizedStringResource: LocalizedStringResource { get }
}

extension AttributedString {
    /// How values are put into localized attributed text.
    public struct LocalizationOptions {
        public var replacements: [any CVarArg]?
        public var concepts: [InflectionConcept]?
        /// Whether marked words follow the numbers in the text.
        public var inflect = true
        public var applyReplacementIndexAttribute = false

        public init() {}

        public static func termsOfAddressConcept(_ termsOfAddress: [TermOfAddress]) -> LocalizationOptions {
            var options = LocalizationOptions()
            options.concepts = [.termsOfAddress(termsOfAddress)]
            return options
        }

        public static func localizedPhraseConcept(_ phrase: String) -> LocalizationOptions {
            var options = LocalizationOptions()
            options.concepts = [.localizedPhrase(phrase)]
            return options
        }
    }

    public struct FormattingOptions : OptionSet, Sendable {
        public let rawValue: UInt

        public init(rawValue: UInt) { self.rawValue = rawValue }

        /// Marks every value with its place in the key.
        public static let applyReplacementIndexAttribute = FormattingOptions(rawValue: 1 << 1)
    }

    public struct InterpolationOptions : OptionSet, Sendable {
        public let rawValue: UInt

        public init(rawValue: UInt) { self.rawValue = rawValue }

        /// The text keeps only its own attributes, not those around its place.
        public static let insertAttributesWithoutMerging = InterpolationOptions(rawValue: 1 << 0)
    }
}

/// A key found in the language files, with the values to put in.
private struct LocalizedLookup {
    let format: String
    let arguments: [String.LocalizationValue.FormatArgument]
    let replacements: [any CVarArg]
    let locale: Locale
    let language: String

    init(
        key: String,
        value: String.LocalizationValue,
        replacements: [any CVarArg]?,
        table: String?,
        bundle: Bundle?,
        locale: Locale?
    ) {
        let bundle = bundle ?? .main
        format = bundle.localizedString(forKey: key, value: value.key, table: table)
        arguments = value.arguments
        self.replacements = replacements ?? []
        self.locale = locale ?? .current
        language = bundle.preferredLocalizations.first ?? "en"
    }

    init(_ resource: LocalizedStringResource, replacements: [any CVarArg]?) {
        var bundle = Bundle(url: resource._bundleURL) ?? .main
        var language = bundle.preferredLocalizations.first ?? "en"
        // A resource may ask for another language than the phone's.
        let wanted = Bundle.preferredLocalizations(
            from: bundle.localizations, forPreferences: [resource.locale.identifier]
        ).first
        if let wanted, wanted != language, Locale(identifier: wanted).languageCode == resource.locale.languageCode,
            let folder = bundle.path(forResource: wanted, ofType: "lproj"), let other = Bundle(path: folder) {
            bundle = other
            language = wanted
        }
        format = bundle.localizedString(forKey: resource.key, value: resource.defaultValue.key, table: resource.table)
        arguments = resource.defaultValue.arguments
        self.replacements = replacements ?? []
        locale = resource.locale
        self.language = language
    }

    /// The values as format arguments. Places left open take the replacements in order.
    private var values: [any CVarArg] {
        var open = replacements.makeIterator()
        return arguments.map { argument in
            var replacement: (any CVarArg)?
            if case .placeholder = argument.storage { replacement = open.next() }
            let value = argument.argument(locale, replacement: replacement)
            return (value as? String).map { isolated($0) } ?? value
        }
    }

    /// Text that runs the other way than the language, kept from turning its neighbors around.
    private func isolated(_ text: String) -> String { runsOtherWay(text) ? "\u{2068}\(text)\u{2069}" : text }

    private func runsOtherWay(_ text: String) -> Bool {
        let isRightToLeft = Locale(identifier: language).language.characterDirection == .rightToLeft
        return text.unicodeScalars.contains { scalar in
            guard scalar.value > 0x2F, scalar.properties.isAlphabetic else { return false }
            let isRightToLeftLetter = switch scalar.value {
            case 0x590...0x8FF, 0xFB1D...0xFDFF, 0xFE70...0xFEFF, 0x10800...0x10FFF, 0x1E800...0x1EFFF: true
            default: false
            }
            return isRightToLeftLetter != isRightToLeft
        }
    }

    var text: String {
        arguments.isEmpty ? format : String(format: format, locale: locale, arguments: values)
    }

    func attributedText(_ scope: (any AttributeScope.Type)?, marksPlaces: Bool, inflects: Bool) -> AttributedString {
        let values = values
        let source = arguments.isEmpty ? format : PluralFormat.choose(format, values)
        let options = AttributedString.MarkdownParsingOptions(
            allowsExtendedAttributes: true, interpretedSyntax: .inlineOnlyPreservingWhitespace, languageCode: language)
        func read<Scope : AttributeScope>(_ scope: Scope.Type) throws -> AttributedString {
            try AttributedString(markdown: source, including: scope, options: options)
        }
        let read = try? scope.map { try read($0) } ?? AttributedString(markdown: source, options: options)
        var made = read ?? AttributedString(source, attributes: AttributeContainer().languageIdentifier(language))
        if !arguments.isEmpty { fill(&made, values, marksPlaces) }
        if inflects { made = made.inflected(arguments: arguments.map(\.number)) }
        return made
    }

    private func fill(_ text: inout AttributedString, _ values: [any CVarArg], _ marksPlaces: Bool) {
        let codes = FormatCode.find(in: String(text.characters))
        for code in codes.reversed() {
            let start = text.characters.index(text.startIndex, offsetBy: code.place)
            let range = start..<text.characters.index(start, offsetBy: code.length)
            guard let index = code.argument else {
                text.characters.replaceSubrange(range, with: "%")
                continue
            }
            guard arguments.indices.contains(index) else { continue }
            let around = text[range].runs.first?.attributes ?? AttributeContainer()
            var part: AttributedString
            if code.takesObject, let (own, options) = arguments[index].attributedText(locale) {
                part = runsOtherWay(
                    String(own.characters)
                ) ? AttributedString("\u{2068}") + own + AttributedString("\u{2069}") : own
                if !options.contains(.insertAttributesWithoutMerging) {
                    part.mergeAttributes(around, mergePolicy: .keepCurrent)
                }
            } else {
                part = AttributedString(
                    String(format: code.text, locale: locale, arguments: [values[index]]), attributes: around
                )
            }
            arguments[index].mark(&part)
            if marksPlaces { part.replacementIndex = index + 1 }
            text.replaceSubrange(range, with: part)
        }
    }
}

extension String.LocalizationValue.FormatArgument {
    fileprivate var number: Double? { numericValue?.number }

    private typealias Numeric =
        AttributeScopes.FoundationAttributes.LocalizedStringArgumentAttributes.LocalizedNumericArgumentAttribute.Value

    private var numericValue: Numeric? {
        switch plainValue {
        case let value as Decimal: .decimal(value)
        case let value as any SignedInteger: .int(Int64(truncatingIfNeeded: value))
        case let value as any UnsignedInteger: .uint(UInt64(truncatingIfNeeded: value))
        case let value as Double: .double(value)
        case let value as Float: .double(Double(value))
        case let value as CGFloat: .double(Double(value))
        default: nil
        }
    }

    /// Notes on the text which number, date or address it shows.
    fileprivate func mark(_ text: inout AttributedString) {
        if let numericValue { text.localizedNumericArgument = numericValue }
        switch plainValue {
        case let value as Date: text.localizedDateArgument = value
        case let value as Range<Date>: text.localizedDateIntervalArgument = value
        case let value as URL: text.localizedURLArgument = value
        default: break
        }
    }
}

/// One code in a format, such as "%lld" or "%2$@".
private struct FormatCode {
    /// Where it starts and how long it is, in characters.
    var place: Int
    var length: Int
    /// Which value it shows, from zero; nothing for "%%".
    var argument: Int?
    /// The code without its position.
    var text: String

    var takesObject: Bool { text.last == "@" }

    static func find(in format: String) -> [FormatCode] {
        let characters = Array(format)
        var found: [FormatCode] = [], next = 0, place = 0
        while place < characters.count {
            guard characters[place] == "%" else {
                place += 1
                continue
            }
            var end = place + 1, digits = ""
            while end < characters.count, characters[end].isASCII, characters[end].isNumber {
                digits.append(characters[end])
                end += 1
            }
            var position: Int?
            if end < characters.count, characters[end] == "$" {
                position = Int(digits)
                end += 1
                digits = ""
            }
            var body = digits
            while end < characters.count, "0123456789-+ #'.*hlqLztj".contains(characters[end]) {
                body.append(characters[end])
                end += 1
            }
            guard end < characters.count else { break }
            let isPercent = characters[end] == "%"
            body.append(characters[end])
            found.append(FormatCode(
                place: place, length: end + 1 - place, argument: isPercent ? nil : (position.map { $0 - 1 } ?? next),
                text: "%" + body))
            if !isPercent, position == nil { next += 1 }
            place = end + 1
        }
        return found
    }
}

/// Formats with a wording for each number, from an app's `.stringsdict` files. The bridge's strings know them.
private enum PluralFormat {
    static func choose(_ format: String, _ values: [any CVarArg]) -> String {
        let choose = Selector(("gamebridge_formatForValues:"))
        let text = format as NSString
        guard text.responds(to: choose) else { return format }
        let numbers = values.map {
            ($0 as? NSNumber) ?? NSNumber(value: ($0 as? any BinaryInteger).map { Double($0) } ?? ($0 as? Double) ?? 0)
        }
        return text.perform(choose, with: numbers)?.takeUnretainedValue() as? String ?? format
    }
}

extension String {
    @_semantics("string.init_localized")
    public init(
        localized keyAndValue: String.LocalizationValue, table: String? = nil, bundle: Bundle? = nil,
        locale: Locale = .current,
        comment: StaticString? = nil
    ) {
        self = LocalizedLookup(
            key: keyAndValue.key, value: keyAndValue, replacements: nil, table: table, bundle: bundle, locale: locale
        ).text
    }

    @_semantics("string.init_localized")
    public init(
        localized key: StaticString, defaultValue: String.LocalizationValue, table: String? = nil,
        bundle: Bundle? = nil,
        locale: Locale = .current, comment: StaticString? = nil
    ) {
        self = LocalizedLookup(
            key: key.description, value: defaultValue, replacements: nil, table: table, bundle: bundle, locale: locale
        ).text
    }

    @_semantics("string.init_localized")
    public init(
        localized keyAndValue: String.LocalizationValue, options: String.LocalizationOptions, table: String? = nil,
        bundle: Bundle? = nil,
        locale: Locale = .current, comment: StaticString? = nil
    ) {
        self = LocalizedLookup(
            key: keyAndValue.key, value: keyAndValue, replacements: options.replacements, table: table, bundle: bundle,
            locale: locale
        ).text
    }

    @_semantics("string.init_localized")
    public init(
        localized key: StaticString, defaultValue: String.LocalizationValue, options: String.LocalizationOptions,
        table: String? = nil,
        bundle: Bundle? = nil, locale: Locale = .current, comment: StaticString? = nil
    ) {
        self = LocalizedLookup(
            key: key.description, value: defaultValue, replacements: options.replacements, table: table, bundle: bundle,
            locale: locale
        ).text
    }

    @_disfavoredOverload
    public init(localized resource: LocalizedStringResource) {
        self = LocalizedLookup(resource, replacements: nil).text
    }

    @_disfavoredOverload
    public init(localized resource: LocalizedStringResource, options: String.LocalizationOptions) {
        self = LocalizedLookup(resource, replacements: options.replacements).text
    }
}

extension AttributedString {
    private init(_ lookup: LocalizedLookup, _ options: LocalizationOptions, _ scope: (any AttributeScope.Type)?) {
        self = lookup.attributedText(
            scope, marksPlaces: options.applyReplacementIndexAttribute, inflects: options.inflect
        )
    }

    private init(_ lookup: LocalizedLookup, _ options: FormattingOptions, _ scope: (any AttributeScope.Type)?) {
        self = lookup.attributedText(
            scope, marksPlaces: options.contains(.applyReplacementIndexAttribute), inflects: true
        )
    }

    @_semantics("attributed_string.init_localized")
    public init(
        localized key: String.LocalizationValue, options: FormattingOptions = [], table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil
    ) {
        self.init(
            LocalizedLookup(key: key.key, value: key, replacements: nil, table: table, bundle: bundle, locale: locale),
            options, nil)
    }

    @_semantics("attributed_string.init_localized")
    public init(
        localized key: StaticString, defaultValue: String.LocalizationValue, options: FormattingOptions = [],
        table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil
    ) {
        self.init(
            LocalizedLookup(
                key: key.description,
                value: defaultValue,
                replacements: nil,
                table: table,
                bundle: bundle,
                locale: locale
            ),
            options, nil)
    }

    @_semantics("attributed_string.init_localized")
    public init(
        localized key: String.LocalizationValue, options: LocalizationOptions, table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil
    ) {
        self.init(
            LocalizedLookup(
                key: key.key,
                value: key,
                replacements: options.replacements,
                table: table,
                bundle: bundle,
                locale: locale
            ),
            options, nil)
    }

    @_semantics("attributed_string.init_localized")
    public init(
        localized key: StaticString, defaultValue: String.LocalizationValue, options: LocalizationOptions,
        table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil
    ) {
        self.init(
            LocalizedLookup(
                key: key.description,
                value: defaultValue,
                replacements: options.replacements,
                table: table,
                bundle: bundle,
                locale: locale
            ),
            options, nil)
    }

    @_semantics("attributed_string.init_localized")
    public init<S : AttributeScope>(
        localized key: String.LocalizationValue, options: FormattingOptions = [], table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil,
        including scope: KeyPath<AttributeScopes, S.Type>
    ) {
        self.init(
            LocalizedLookup(key: key.key, value: key, replacements: nil, table: table, bundle: bundle, locale: locale),
            options, S.self)
    }

    @_semantics("attributed_string.init_localized")
    public init<S : AttributeScope>(
        localized key: StaticString, defaultValue: String.LocalizationValue, options: FormattingOptions = [],
        table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil,
        including scope: KeyPath<AttributeScopes, S.Type>
    ) {
        self.init(
            LocalizedLookup(
                key: key.description,
                value: defaultValue,
                replacements: nil,
                table: table,
                bundle: bundle,
                locale: locale
            ),
            options, S.self)
    }

    @_semantics("attributed_string.init_localized")
    public init<S : AttributeScope>(
        localized key: String.LocalizationValue, options: LocalizationOptions, table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil,
        including scope: KeyPath<AttributeScopes, S.Type>
    ) {
        self.init(
            LocalizedLookup(
                key: key.key,
                value: key,
                replacements: options.replacements,
                table: table,
                bundle: bundle,
                locale: locale
            ),
            options, S.self)
    }

    @_semantics("attributed_string.init_localized")
    public init<S : AttributeScope>(
        localized key: StaticString, defaultValue: String.LocalizationValue, options: LocalizationOptions,
        table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil,
        including scope: KeyPath<AttributeScopes, S.Type>
    ) {
        self.init(
            LocalizedLookup(
                key: key.description,
                value: defaultValue,
                replacements: options.replacements,
                table: table,
                bundle: bundle,
                locale: locale
            ),
            options, S.self)
    }

    @_semantics("attributed_string.init_localized")
    public init<S : AttributeScope>(
        localized key: String.LocalizationValue, options: FormattingOptions = [], table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil, including scope: S.Type
    ) {
        self.init(
            LocalizedLookup(key: key.key, value: key, replacements: nil, table: table, bundle: bundle, locale: locale),
            options, scope)
    }

    @_semantics("attributed_string.init_localized")
    public init<S : AttributeScope>(
        localized key: StaticString, defaultValue: String.LocalizationValue, options: FormattingOptions = [],
        table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil, including scope: S.Type
    ) {
        self.init(
            LocalizedLookup(
                key: key.description,
                value: defaultValue,
                replacements: nil,
                table: table,
                bundle: bundle,
                locale: locale
            ),
            options, scope)
    }

    @_semantics("attributed_string.init_localized")
    public init<S : AttributeScope>(
        localized key: String.LocalizationValue, options: LocalizationOptions, table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil, including scope: S.Type
    ) {
        self.init(
            LocalizedLookup(
                key: key.key,
                value: key,
                replacements: options.replacements,
                table: table,
                bundle: bundle,
                locale: locale
            ),
            options, scope)
    }

    @_semantics("attributed_string.init_localized")
    public init<S : AttributeScope>(
        localized key: StaticString, defaultValue: String.LocalizationValue, options: LocalizationOptions,
        table: String? = nil,
        bundle: Bundle? = nil, locale: Locale? = nil, comment: StaticString? = nil, including scope: S.Type
    ) {
        self.init(
            LocalizedLookup(
                key: key.description,
                value: defaultValue,
                replacements: options.replacements,
                table: table,
                bundle: bundle,
                locale: locale
            ),
            options, scope)
    }

    @_disfavoredOverload
    public init(localized resource: LocalizedStringResource) {
        self.init(LocalizedLookup(resource, replacements: nil), LocalizationOptions(), nil)
    }

    @_disfavoredOverload
    public init<S : AttributeScope>(
        localized resource: LocalizedStringResource, including scope: KeyPath<AttributeScopes, S.Type>
    ) {
        self.init(LocalizedLookup(resource, replacements: nil), LocalizationOptions(), S.self)
    }

    @_disfavoredOverload
    public init<S : AttributeScope>(localized resource: LocalizedStringResource, including scope: S.Type) {
        self.init(LocalizedLookup(resource, replacements: nil), LocalizationOptions(), scope)
    }

    @_disfavoredOverload
    public init(localized resource: LocalizedStringResource, options: LocalizationOptions) {
        self.init(LocalizedLookup(resource, replacements: options.replacements), options, nil)
    }

    @_disfavoredOverload
    public init<S : AttributeScope>(
        localized resource: LocalizedStringResource, options: LocalizationOptions,
        including scope: KeyPath<AttributeScopes, S.Type>
    ) {
        self.init(LocalizedLookup(resource, replacements: options.replacements), options, S.self)
    }

    @_disfavoredOverload
    public init<S : AttributeScope>(
        localized resource: LocalizedStringResource, options: LocalizationOptions, including scope: S.Type
    ) {
        self.init(LocalizedLookup(resource, replacements: options.replacements), options, scope)
    }
}
