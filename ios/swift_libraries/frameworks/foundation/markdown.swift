// Reading Markdown into attributed text.
//
// Used by: `AttributedString(markdown:)`, `AttributedString(contentsOf:)`, localized text, the toolkit's `Text`, and
// the
//   Objective-C calls `initWithMarkdown...` through `gamebridge_read_markdown`.
// Uses: cmark-gfm, the open reader that Swift's own tools use, for the grammar; our intents for the result.
// Main parts, in order: the options and source positions, the initializers, walking the read tree, the attributes of
//   `^[text](name: value)`, and the Objective-C forms.

internal import cmark_gfm
internal import cmark_gfm_extensions

extension AttributedString {
    /// How Markdown is read.
    public struct MarkdownParsingOptions : Sendable {
        /// What happens to text that can't be read.
        public enum FailurePolicy : Int, Sendable {
            case throwError
            case returnPartiallyParsedIfPossible
        }

        /// Which parts of Markdown are read.
        public enum InterpretedSyntax : Int, Sendable {
            case full
            case inlineOnly
            case inlineOnlyPreservingWhitespace
        }

        public var allowsExtendedAttributes: Bool
        public var interpretedSyntax: InterpretedSyntax
        public var failurePolicy: FailurePolicy
        public var languageCode: String?
        public var appliesSourcePositionAttributes: Bool

        public init(
            allowsExtendedAttributes: Bool = false, interpretedSyntax: InterpretedSyntax = .full,
            failurePolicy: FailurePolicy = .throwError, languageCode: String? = nil
        ) {
            self.init(
                allowsExtendedAttributes: allowsExtendedAttributes, interpretedSyntax: interpretedSyntax,
                failurePolicy: failurePolicy, languageCode: languageCode, appliesSourcePositionAttributes: false)
        }

        public init(
            allowsExtendedAttributes: Bool = false, interpretedSyntax: InterpretedSyntax = .full,
            failurePolicy: FailurePolicy = .throwError, languageCode: String? = nil,
            appliesSourcePositionAttributes: Bool
        ) {
            self.allowsExtendedAttributes = allowsExtendedAttributes
            self.interpretedSyntax = interpretedSyntax
            self.failurePolicy = failurePolicy
            self.languageCode = languageCode
            self.appliesSourcePositionAttributes = appliesSourcePositionAttributes
        }
    }

    /// Where in the Markdown a piece of text came from. Lines and columns count from one, columns in UTF-8 bytes.
    public struct MarkdownSourcePosition : Hashable, Codable, Sendable {
        public let startLine: Int
        public let startColumn: Int
        public let endLine: Int
        public let endColumn: Int
        internal var startOffsets: Offsets?
        internal var endOffsets: Offsets?

        /// The place of one byte, counted from the start of the Markdown.
        internal struct Offsets : Hashable, Sendable {
            var utf8: Int
            var utf8NextCodePoint: Int
            var utf16: Int
            var utf16CurrentCodePointLength: Int
        }

        private enum CodingKeys : String, CodingKey {
            case startLine, startColumn, endLine, endColumn
        }

        public init(startLine: Int, startColumn: Int, endLine: Int, endColumn: Int) {
            self.startLine = startLine
            self.startColumn = startColumn
            self.endLine = endLine
            self.endColumn = endColumn
        }

        public static func == (first: Self, second: Self) -> Bool {
            (first.startLine, first.startColumn, first.endLine, first.endColumn)
                == (second.startLine, second.startColumn, second.endLine, second.endColumn)
        }

        public func hash(into hasher: inout Hasher) {
            hasher.combine(startLine)
            hasher.combine(startColumn)
            hasher.combine(endLine)
            hasher.combine(endColumn)
        }

        /// The first and last byte in `text`; nothing when the text is shorter.
        internal func calculateOffsets(within text: some StringProtocol) -> (start: Offsets, end: Offsets)? {
            var line = 1, column = 1, utf8 = 0, utf16 = 0
            var start: Offsets?
            for scalar in text.unicodeScalars {
                let length = UTF8.width(scalar), length16 = UTF16.width(scalar)
                func offsets(_ wanted: Int) -> Offsets {
                    Offsets(
                        utf8: utf8 + wanted - column,
                        utf8NextCodePoint: utf8 + length,
                        utf16: utf16,
                        utf16CurrentCodePointLength: length16
                    )
                }
                if line == startLine, (column..<column + length).contains(startColumn) { start = offsets(startColumn) }
                if line == endLine, (column..<column + length).contains(endColumn), let start {
                    return (start, offsets(endColumn))
                }
                utf8 += length
                utf16 += length16
                if scalar == "\n" {
                    line += 1
                    column = 1
                } else {
                    column += length
                }
            }
            return nil
        }
    }

    public init(markdown: String, options: MarkdownParsingOptions = .init(), baseURL: URL? = nil) throws {
        try self.init(markdown: Array(markdown.utf8), scope: nil, options: options, baseURL: baseURL)
    }

    public init<S : AttributeScope>(
        markdown: String, including scope: KeyPath<AttributeScopes, S.Type>, options: MarkdownParsingOptions = .init(),
        baseURL: URL? = nil
    ) throws {
        try self.init(markdown: markdown, including: S.self, options: options, baseURL: baseURL)
    }

    public init<S : AttributeScope>(
        markdown: String, including scope: S.Type, options: MarkdownParsingOptions = .init(), baseURL: URL? = nil
    ) throws {
        try self.init(markdown: Array(markdown.utf8), scope: scope, options: options, baseURL: baseURL)
    }

    public init(markdown: Data, options: MarkdownParsingOptions = .init(), baseURL: URL? = nil) throws {
        try self.init(markdown: Array(markdown), scope: nil, options: options, baseURL: baseURL)
    }

    public init<S : AttributeScope>(
        markdown: Data, including scope: KeyPath<AttributeScopes, S.Type>, options: MarkdownParsingOptions = .init(),
        baseURL: URL? = nil
    ) throws {
        try self.init(markdown: markdown, including: S.self, options: options, baseURL: baseURL)
    }

    public init<S : AttributeScope>(
        markdown: Data, including scope: S.Type, options: MarkdownParsingOptions = .init(), baseURL: URL? = nil
    ) throws {
        try self.init(markdown: Array(markdown), scope: scope, options: options, baseURL: baseURL)
    }

    public init(contentsOf url: URL, options: MarkdownParsingOptions = .init(), baseURL: URL? = nil) throws {
        try self.init(markdown: Data(contentsOf: url), options: options, baseURL: baseURL)
    }

    public init<S : AttributeScope>(
        contentsOf url: URL, including scope: KeyPath<AttributeScopes, S.Type>,
        options: MarkdownParsingOptions = .init(), baseURL: URL? = nil
    ) throws {
        try self.init(contentsOf: url, including: S.self, options: options, baseURL: baseURL)
    }

    public init<S : AttributeScope>(
        contentsOf url: URL, including scope: S.Type, options: MarkdownParsingOptions = .init(), baseURL: URL? = nil
    ) throws {
        try self.init(markdown: Data(contentsOf: url), including: scope, options: options, baseURL: baseURL)
    }

    private init(
        markdown: [UInt8], scope: (any AttributeScope.Type)?, options: MarkdownParsingOptions, baseURL: URL?
    ) throws {
        guard String(validating: markdown, as: UTF8.self) != nil else { throw CocoaError(.fileReadCorruptFile) }
        // Whoever names a set of keys wants its marks read; otherwise the option says so.
        var options = options
        if scope != nil { options.allowsExtendedAttributes = true }
        let keys = (scope ?? AttributeScopes.FoundationAttributes.self).markdownKeyTypes()
        var reader = MarkdownReader(options: options, baseURL: baseURL, keys: keys)
        try reader.read(markdown)
        if let scope { reader.keepOnly(Set(scope.attributeKeyTypes().keys)) }
        self = reader.made
    }
}

private typealias Node = UnsafeMutablePointer<cmark_node>

/// Walks through read Markdown and collects its text.
private struct MarkdownReader {
    typealias Keys = [String : any MarkdownDecodableAttributedStringKey.Type]

    let options: AttributedString.MarkdownParsingOptions
    let baseURL: URL?
    let keys: Keys
    var made = AttributedString()
    private var lastIdentity = 0

    init(options: AttributedString.MarkdownParsingOptions, baseURL: URL?, keys: Keys) {
        self.options = options
        self.baseURL = baseURL
        self.keys = keys
    }

    /// Whether the reader's additions are known to it; they are added once.
    private static let additions: Void = cmark_gfm_core_extensions_ensure_registered()

    mutating func read(_ bytes: [UInt8]) throws {
        _ = Self.additions
        var flags = Int32(CMARK_OPT_DEFAULT)
        switch options.interpretedSyntax {
        case .full: break
        case .inlineOnly: flags |= 1 << 18
        case .inlineOnlyPreservingWhitespace: flags |= 1 << 18 | 1 << 19
        }
        guard let parser = cmark_parser_new(flags) else { return }
        defer { cmark_parser_free(parser) }
        for name in ["autolink", "strikethrough", "table"] {
            if let addition = cmark_find_syntax_extension(name) {
                cmark_parser_attach_syntax_extension(parser, addition)
            }
        }
        bytes.withUnsafeBytes {
            cmark_parser_feed(parser, $0.baseAddress?.assumingMemoryBound(to: CChar.self), $0.count)
        }
        guard let document = cmark_parser_finish(parser) else { return }
        defer { cmark_node_free(document) }
        var attributes = AttributeContainer()
        if let language = options.languageCode { attributes.languageIdentifier = language }
        try walk(document, attributes, inside: nil)
    }

    mutating func keepOnly(_ names: Set<String>) {
        made._guts.runs(in: made._guts.utf8OffsetRange).updateEach { attributes, _, modified in
            modified = false
            for key in attributes.keys where !names.contains(key) {
                attributes[key] = nil
                modified = true
            }
        }
    }

    private mutating func walkChildren(
        of node: Node, _ attributes: AttributeContainer, inside block: PresentationIntent?
    ) throws {
        var child = cmark_node_first_child(node)
        while let next = child {
            try walk(next, attributes, inside: block)
            child = cmark_node_next(next)
        }
    }

    private mutating func open(
        _ kind: PresentationIntent.Kind, inside block: PresentationIntent?
    ) -> PresentationIntent {
        lastIdentity += 1
        return PresentationIntent(kind, identity: lastIdentity, parent: block)
    }

    private mutating func add(_ text: String, _ attributes: AttributeContainer, from node: Node? = nil) {
        guard !text.isEmpty else { return }
        var attributes = attributes
        if let node, options.appliesSourcePositionAttributes {
            attributes.markdownSourcePosition = AttributedString.MarkdownSourcePosition(
                startLine: Int(cmark_node_get_start_line(node)), startColumn: Int(cmark_node_get_start_column(node)),
                endLine: Int(cmark_node_get_end_line(node)), endColumn: Int(cmark_node_get_end_column(node)))
        }
        made.append(AttributedString(text, attributes: attributes))
    }

    private mutating func walk(
        _ node: Node, _ attributes: AttributeContainer, inside block: PresentationIntent?
    ) throws {
        if let kind = blockKind(node) {
            let block = open(kind, inside: block)
            var attributes = attributes
            attributes.presentationIntent = block
            switch kind {
            case .codeBlock: add(text(cmark_node_get_literal(node)), attributes, from: node)
            case .thematicBreak: add("\u{2E3B}", attributes, from: node)
            default: try walkChildren(of: node, attributes, inside: block)
            }
            return
        }
        try walkInline(node, attributes, inside: block)
    }

    private func blockKind(_ node: Node) -> PresentationIntent.Kind? {
        switch cmark_node_get_type(node) {
        case CMARK_NODE_PARAGRAPH: return options.interpretedSyntax == .full ? .paragraph : nil
        case CMARK_NODE_HEADING: return .header(level: Int(cmark_node_get_heading_level(node)))
        case CMARK_NODE_LIST: return cmark_node_get_list_type(node) == CMARK_ORDERED_LIST
            ? .orderedList : .unorderedList
        case CMARK_NODE_ITEM: return .listItem(ordinal: ordinal(of: node))
        case CMARK_NODE_CODE_BLOCK:
            let language = text(cmark_node_get_fence_info(node))
            return .codeBlock(languageHint: language.isEmpty ? nil : language)
        case CMARK_NODE_BLOCK_QUOTE: return .blockQuote
        case CMARK_NODE_THEMATIC_BREAK: return .thematicBreak
        default: break
        }
        switch text(cmark_node_get_type_string(node)) {
        case "table":
            let count = Int(cmark_gfm_extensions_get_table_columns(node))
            let marks = cmark_gfm_extensions_get_table_alignments(node)
            return .table(columns: (0..<count).map { column in
                switch marks?[column] {
                case UInt8(ascii: "c"): .init(alignment: .center)
                case UInt8(ascii: "r"): .init(alignment: .right)
                default: .init(alignment: .left)
                }
            })
        case "table_header": return .tableHeaderRow
        case "table_row": return .tableRow(rowIndex: place(of: node))
        case "table_cell": return .tableCell(columnIndex: place(of: node))
        default: return nil
        }
    }

    /// How many nodes come before this one.
    private func place(of node: Node) -> Int {
        var count = 0
        var before = cmark_node_previous(node)
        while let next = before {
            count += 1
            before = cmark_node_previous(next)
        }
        return count
    }

    private func ordinal(of item: Node) -> Int {
        guard let list = cmark_node_parent(item), cmark_node_get_list_type(list) == CMARK_ORDERED_LIST else {
            return place(of: item) + 1
        }
        return Int(cmark_node_get_list_start(list)) + place(of: item)
    }

    private mutating func walkInline(
        _ node: Node, _ attributes: AttributeContainer, inside block: PresentationIntent?
    ) throws {
        var attributes = attributes
        func mark(_ intent: InlinePresentationIntent) {
            attributes.inlinePresentationIntent = (attributes.inlinePresentationIntent ?? []).union(intent)
        }
        switch cmark_node_get_type(node) {
        case CMARK_NODE_TEXT: add(text(cmark_node_get_literal(node)), attributes, from: node)
        case CMARK_NODE_SOFTBREAK:
            mark(.softBreak)
            add(" ", attributes)
        case CMARK_NODE_LINEBREAK:
            mark(.lineBreak)
            add("\n", attributes)
        case CMARK_NODE_CODE:
            mark(.code)
            add(text(cmark_node_get_literal(node)), attributes, from: node)
        case CMARK_NODE_HTML_INLINE:
            mark(.inlineHTML)
            add(text(cmark_node_get_literal(node)), attributes, from: node)
        case CMARK_NODE_HTML_BLOCK:
            mark(.blockHTML)
            add(text(cmark_node_get_literal(node)), attributes, from: node)
        case CMARK_NODE_EMPH:
            mark(.emphasized)
            try walkChildren(of: node, attributes, inside: block)
        case CMARK_NODE_STRONG:
            mark(.stronglyEmphasized)
            try walkChildren(of: node, attributes, inside: block)
        case CMARK_NODE_LINK:
            attributes.link = url(node)
            describe(node, &attributes)
            addPlain(node, attributes)
        case CMARK_NODE_IMAGE:
            attributes.imageURL = url(node)
            describe(node, &attributes)
            if cmark_node_first_child(node) == nil {
                add("\u{FFFC}", attributes, from: node)
            } else {
                addPlain(node, attributes)
            }
        case CMARK_NODE_ATTRIBUTE:
            if options.allowsExtendedAttributes {
                attributes.merge(try MarkedAttributes.read(text(cmark_node_get_attributes(node)), keys))
            }
            try walkChildren(of: node, attributes, inside: block)
        default:
            if text(cmark_node_get_type_string(node)) == "strikethrough" { mark(.strikethrough) }
            try walkChildren(of: node, attributes, inside: block)
        }
    }

    private func url(_ node: Node) -> URL? {
        let address = text(cmark_node_get_url(node))
        return address.isEmpty ? nil : URL(string: address, relativeTo: baseURL)
    }

    /// Adds the words of a link or a picture. Emphasis and line ends inside them are lost, as in Apple's reader.
    private mutating func addPlain(_ node: Node, _ attributes: AttributeContainer) {
        let only = cmark_node_first_child(node).flatMap { cmark_node_next($0) == nil ? $0 : nil }
        add(plainText(node), attributes, from: only ?? node)
    }

    private func plainText(_ node: Node) -> String {
        var words = ""
        var child = cmark_node_first_child(node)
        while let inner = child {
            words += cmark_node_first_child(inner) == nil ? text(cmark_node_get_literal(inner)) : plainText(inner)
            child = cmark_node_next(inner)
        }
        return words
    }

    private func describe(_ node: Node, _ attributes: inout AttributeContainer) {
        let title = text(cmark_node_get_title(node))
        if !title.isEmpty { attributes.alternateDescription = title }
    }

    private func text(_ characters: UnsafePointer<CChar>?) -> String { characters.map { String(cString: $0) } ?? "" }
}

/// The attributes written as `^[text](name: value, other: value)`, which is JSON 5 without its outer braces.
private struct MarkedAttributes : DecodableWithConfiguration {
    var attributes = AttributeContainer()

    static func read(_ text: String, _ keys: MarkdownReader.Keys) throws -> AttributeContainer {
        let decoder = JSONDecoder()
        decoder.allowsJSON5 = true
        return try decoder.decode(MarkedAttributes.self, from: Data("{\(text)}".utf8), configuration: keys).attributes
    }

    private struct Name : CodingKey {
        var stringValue: String
        var intValue: Int? { nil }

        init(stringValue: String) { self.stringValue = stringValue }

        init?(intValue: Int) { nil }
    }

    init(from decoder: Decoder, configuration keys: MarkdownReader.Keys) throws {
        let values = try decoder.container(keyedBy: Name.self)
        for name in values.allKeys {
            guard let key = keys[name.stringValue] else { continue }
            func read<Key : MarkdownDecodableAttributedStringKey>(_: Key.Type) throws {
                attributes.storage[assumingSendable: Key.self] = try Key.decodeMarkdown(
                    from: values.superDecoder(forKey: name)
                )
            }
            try read(key)
        }
    }
}

extension AttributedString.MarkdownParsingOptions : _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __NSAttributedStringMarkdownParsingOptions

    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> __NSAttributedStringMarkdownParsingOptions {
        let made = __NSAttributedStringMarkdownParsingOptions()
        made.allowsExtendedAttributes = allowsExtendedAttributes
        made.interpretedSyntax = __NSAttributedStringMarkdownInterpretedSyntax(rawValue: interpretedSyntax.rawValue)!
        made.failurePolicy = __NSAttributedStringMarkdownParsingFailurePolicy(rawValue: failurePolicy.rawValue)!
        made.languageCode = languageCode
        made.appliesSourcePositionAttributes = appliesSourcePositionAttributes
        return made
    }

    public static func _forceBridgeFromObjectiveC(
        _ x: __NSAttributedStringMarkdownParsingOptions, result: inout Self?
    ) {
        result = _unconditionallyBridgeFromObjectiveC(x)
    }

    public static func _conditionallyBridgeFromObjectiveC(
        _ x: __NSAttributedStringMarkdownParsingOptions, result: inout Self?
    ) -> Bool {
        _forceBridgeFromObjectiveC(x, result: &result)
        return true
    }

    @_effects(readonly)
    public static func _unconditionallyBridgeFromObjectiveC(
        _ source: __NSAttributedStringMarkdownParsingOptions?
    ) -> Self {
        guard let source else { return Self() }
        return Self(
            allowsExtendedAttributes: source.allowsExtendedAttributes,
            interpretedSyntax: InterpretedSyntax(rawValue: source.interpretedSyntax.rawValue) ?? .full,
            failurePolicy: FailurePolicy(rawValue: source.failurePolicy.rawValue) ?? .throwError,
            languageCode: source.languageCode, appliesSourcePositionAttributes: source.appliesSourcePositionAttributes)
    }
}

extension AttributedString.MarkdownSourcePosition : _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __NSAttributedStringMarkdownSourcePosition

    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> __NSAttributedStringMarkdownSourcePosition {
        __NSAttributedStringMarkdownSourcePosition(
            startLine: startLine, startColumn: startColumn, endLine: endLine, endColumn: endColumn
        )
    }

    public static func _forceBridgeFromObjectiveC(
        _ x: __NSAttributedStringMarkdownSourcePosition, result: inout Self?
    ) {
        result = _unconditionallyBridgeFromObjectiveC(x)
    }

    public static func _conditionallyBridgeFromObjectiveC(
        _ x: __NSAttributedStringMarkdownSourcePosition, result: inout Self?
    ) -> Bool {
        _forceBridgeFromObjectiveC(x, result: &result)
        return true
    }

    @_effects(readonly)
    public static func _unconditionallyBridgeFromObjectiveC(
        _ source: __NSAttributedStringMarkdownSourcePosition?
    ) -> Self {
        Self(
            startLine: source?.startLine ?? 0, startColumn: source?.startColumn ?? 0, endLine: source?.endLine ?? 0,
            endColumn: source?.endColumn ?? 0)
    }
}

/// Reads Markdown for `-[NSAttributedString initWithMarkdown:options:baseURL:error:]`; the caller owns what comes back.
@_cdecl("gamebridge_read_markdown")
public func gamebridgeReadMarkdown(
    _ markdown: NSData, _ options: __NSAttributedStringMarkdownParsingOptions?, _ baseURL: NSURL?,
    _ failure: UnsafeMutablePointer<Unmanaged<NSError>?>?
) -> Unmanaged<NSAttributedString>? {
    do {
        let read = try AttributedString(
            markdown: markdown as Data, options: ._unconditionallyBridgeFromObjectiveC(options),
            baseURL: baseURL as URL?
        )
        return Unmanaged.passRetained(NSAttributedString(read))
    } catch {
        failure?.pointee = Unmanaged.passRetained(error as NSError)
        return nil
    }
}
