// What a block of text is: a paragraph, a header, a list item, a table cell and so on, with the blocks around it.
//
// Used by: the Markdown reader, `presentationIntent` attributes and the toolkit's text.
// Uses: Codable, and NSPresentationIntent as the Objective-C form.
// Main parts, in order: PresentationIntent with its kinds, table columns and components, coding a kind,
// and turning it into NSPresentationIntent and back.

/// The blocks a piece of text lies in, innermost first.
public struct PresentationIntent : Hashable, Codable, CustomDebugStringConvertible, Sendable {
    /// One kind of block.
    public enum Kind : Hashable, Codable, CustomDebugStringConvertible, Sendable {
        case paragraph
        case header(level: Int)
        case orderedList
        case unorderedList
        case listItem(ordinal: Int)
        case codeBlock(languageHint: String?)
        case blockQuote
        case thematicBreak
        case table(columns: [TableColumn])
        case tableHeaderRow
        case tableRow(rowIndex: Int)
        case tableCell(columnIndex: Int)

        public var debugDescription: String {
            switch self {
            case .header(let level): "\(name) \(level)"
            case .listItem(let ordinal): "\(name) \(ordinal)"
            case .codeBlock(let language): "\(name) '\(language ?? "<none>")'"
            case .table(let columns): "\(name) \(columns)"
            case .tableRow(let row): "\(name) \(row)"
            case .tableCell(let column): "\(name) \(column)"
            default: name
            }
        }

        private var name: String {
            switch self {
            case .paragraph: "paragraph"
            case .header: "header"
            case .orderedList: "orderedList"
            case .unorderedList: "unorderedList"
            case .listItem: "listItem"
            case .codeBlock: "codeBlock"
            case .blockQuote: "blockQuote"
            case .thematicBreak: "thematicBreak"
            case .table: "table"
            case .tableHeaderRow: "tableHeaderRow"
            case .tableRow: "tableRow"
            case .tableCell: "tableCell"
            }
        }

        public init(from decoder: Decoder) throws {
            var values = try decoder.unkeyedContainer()
            let name = try values.decode(String.self)
            switch name {
            case "paragraph": self = .paragraph
            case "header": self = .header(level: try values.decode(Int.self))
            case "orderedList": self = .orderedList
            case "unorderedList": self = .unorderedList
            case "listItem": self = .listItem(ordinal: try values.decode(Int.self))
            case "codeBlock": self = .codeBlock(
                languageHint: values.isAtEnd ? nil : try values.decodeIfPresent(String.self)
            )
            case "blockQuote": self = .blockQuote
            case "thematicBreak": self = .thematicBreak
            case "table": self = .table(columns: try values.decode([TableColumn].self))
            case "tableHeaderRow": self = .tableHeaderRow
            case "tableRow": self = .tableRow(rowIndex: try values.decode(Int.self))
            case "tableCell": self = .tableCell(columnIndex: try values.decode(Int.self))
            default: throw DecodingError.dataCorruptedError(
                in: values, debugDescription: "Unexpected kind for PresentationIntent"
            )
            }
        }

        public func encode(to encoder: Encoder) throws {
            var values = encoder.unkeyedContainer()
            try values.encode(name)
            switch self {
            case .header(let number), .listItem(let number), .tableRow(let number), .tableCell(let number):
                try values.encode(number)
            case .codeBlock(let language): try values.encode(language)
            case .table(let columns): try values.encode(columns)
            default: break
            }
        }
    }

    /// How a table's column is lined up.
    public struct TableColumn : Hashable, Codable, Sendable {
        public enum Alignment : Int, Hashable, Codable, Sendable {
            case left, center, right
        }

        public var alignment: Alignment

        public init(alignment: Alignment) { self.alignment = alignment }
    }

    /// One block with the number that tells it from its neighbors.
    public struct IntentType : Hashable, Codable, CustomDebugStringConvertible, Sendable {
        public var kind: Kind
        public var identity: Int

        public var debugDescription: String { "\(kind) (id \(identity))" }
    }

    public var components: [IntentType]

    public var count: Int { components.count }

    public var debugDescription: String { components.debugDescription }

    public init(_ kind: Kind, identity: Int, parent: PresentationIntent? = nil) {
        components = [IntentType(kind: kind, identity: identity)] + (parent?.components ?? [])
    }

    public init(types: [IntentType]) { components = types }

    /// Whether text may lie in these blocks: lists and tables hold text only in their items and cells.
    public var isValid: Bool {
        guard let first = components.first else { return false }
        switch first.kind {
        case .orderedList, .unorderedList, .table, .tableHeaderRow, .tableRow: return false
        default: break
        }
        return components.indices.allSatisfy { index in
            Self.fits(components[index].kind, in: index + 1 < components.count ? components[index + 1].kind : nil)
        }
    }

    private static func fits(_ kind: Kind, in outer: Kind?) -> Bool {
        switch (kind, outer) {
        case (.listItem, .orderedList), (.listItem, .unorderedList): true
        case (.tableHeaderRow, .table), (.tableRow, .table): true
        case (.tableCell, .tableHeaderRow), (.tableCell, .tableRow): true
        case (.listItem, _), (.tableHeaderRow, _), (.tableRow, _), (.tableCell, _): false
        case (_, .orderedList), (_, .unorderedList), (_, .codeBlock), (_, .thematicBreak): false
        case (_, .table), (_, .tableHeaderRow), (_, .tableRow): false
        default: true
        }
    }

    /// How many list items and quotes the text lies in.
    public var indentationLevel: Int {
        components.reduce(0) { level, part in
            switch part.kind {
            case .listItem, .blockQuote: level + 1
            default: level
            }
        }
    }
}

extension InlinePresentationIntent : Hashable, Codable {}

extension PresentationIntent : _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __NSPresentationIntent

    public static func _getObjectiveCType() -> Any.Type { __NSPresentationIntent.self }

    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> __NSPresentationIntent {
        var made: __NSPresentationIntent?
        for part in components.reversed() { made = part.bridged(in: made) }
        return made ?? __NSPresentationIntent.paragraphIntent(withIdentity: 0, nestedInside: nil)
    }

    public static func _forceBridgeFromObjectiveC(_ source: __NSPresentationIntent, result: inout PresentationIntent?) {
        result = _unconditionallyBridgeFromObjectiveC(source)
    }

    public static func _conditionallyBridgeFromObjectiveC(
        _ source: __NSPresentationIntent, result: inout PresentationIntent?
    ) -> Bool {
        _forceBridgeFromObjectiveC(source, result: &result)
        return true
    }

    @_effects(readonly)
    public static func _unconditionallyBridgeFromObjectiveC(_ source: __NSPresentationIntent?) -> PresentationIntent {
        var types: [IntentType] = []
        var next = source
        while let intent = next {
            types.append(IntentType(kind: Kind(intent), identity: intent.identity))
            next = intent.parent
        }
        return PresentationIntent(types: types)
    }
}

extension PresentationIntent.IntentType {
    fileprivate func bridged(in outer: __NSPresentationIntent?) -> __NSPresentationIntent {
        typealias Intent = __NSPresentationIntent
        switch kind {
        case .paragraph: return Intent.paragraphIntent(withIdentity: identity, nestedInside: outer)
        case .header(let level): return Intent.headerIntent(withIdentity: identity, level: level, nestedInside: outer)
        case .orderedList: return Intent.orderedListIntent(withIdentity: identity, nestedInside: outer)
        case .unorderedList: return Intent.unorderedListIntent(withIdentity: identity, nestedInside: outer)
        case .listItem(let ordinal): return Intent.listItemIntent(
            withIdentity: identity, ordinal: ordinal, nestedInside: outer
        )
        case .codeBlock(let hint): return Intent.codeBlockIntent(
            withIdentity: identity, languageHint: hint, nestedInside: outer
        )
        case .blockQuote: return Intent.blockQuoteIntent(withIdentity: identity, nestedInside: outer)
        case .thematicBreak: return Intent.thematicBreak(withIdentity: identity, nestedInside: outer)
        case .table(let columns):
            let alignments = columns.map { NSNumber(value: $0.alignment.rawValue) }
            return Intent.tableIntent(
                withIdentity: identity, columnCount: columns.count, alignments: alignments, nestedInside: outer
            )
        case .tableHeaderRow: return Intent.tableHeaderRowIntent(withIdentity: identity, nestedInside: outer)
        case .tableRow(let row): return Intent.tableRowIntent(withIdentity: identity, row: row, nestedInside: outer)
        case .tableCell(let column): return Intent.tableCellIntent(
            withIdentity: identity, column: column, nestedInside: outer
        )
        }
    }
}

extension PresentationIntent.Kind {
    fileprivate init(_ intent: __NSPresentationIntent) {
        switch intent.intentKind {
        case .header: self = .header(level: intent.headerLevel)
        case .orderedList: self = .orderedList
        case .unorderedList: self = .unorderedList
        case .listItem: self = .listItem(ordinal: intent.ordinal)
        case .codeBlock: self = .codeBlock(languageHint: intent.languageHint)
        case .blockQuote: self = .blockQuote
        case .thematicBreak: self = .thematicBreak
        case .table:
            let alignments = intent.columnAlignments ?? []
            self = .table(columns: alignments.map { .init(alignment: .init(rawValue: $0.intValue) ?? .left) })
        case .tableHeaderRow: self = .tableHeaderRow
        case .tableRow: self = .tableRow(rowIndex: intent.row)
        case .tableCell: self = .tableCell(columnIndex: intent.column)
        default: self = .paragraph
        }
    }
}
