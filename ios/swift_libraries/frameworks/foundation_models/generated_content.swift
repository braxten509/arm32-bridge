// The structured value a model writes: nothing, a truth, a number, a text, a list or named parts.
//
// Used by responses, tool arguments, transcripts and every generable type.
// Uses `PartialJSON` for reading and writing JSON.
//
// Main parts, in order: the generation id, the content and its kinds, its making, JSON, reading values.

import Foundation

public struct GenerationID: Sendable, Hashable {
    private let value: UUID

    public init() {
        value = UUID()
    }

    public static func == (a: GenerationID, b: GenerationID) -> Bool {
        a.value == b.value
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(value)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

public struct GeneratedContent: Sendable, Equatable, Generable {
    public var id: GenerationID?
    private var stored: Kind
    private var complete: Bool
    /// A number read as a whole one, kept exactly: a Double holds only 53 bits of it.
    private(set) var exactInteger: Int?

    public static func == (a: GeneratedContent, b: GeneratedContent) -> Bool {
        a.stored == b.stored && a.id == b.id
    }

    public enum Kind: Equatable, Sendable {
        case null
        case bool(Bool)
        case number(Double)
        case string(String)
        case array([GeneratedContent])
        case structure(properties: [String: GeneratedContent], orderedKeys: [String])

        public static func == (a: Kind, b: Kind) -> Bool {
            switch (a, b) {
            case (.null, .null): true
            case (.bool(let one), .bool(let other)): one == other
            case (.number(let one), .number(let other)): one == other
            case (.string(let one), .string(let other)): one == other
            case (.array(let one), .array(let other)): one == other
            case (.structure(let one, let first), .structure(let other, let second)):
                one == other && first == second
            default: false
            }
        }
    }

    public struct ParsingError: LocalizedError, Sendable {
        public var rawContent: String
        public var underlyingError: (any Error)?
        public var debugDescription: String

        public init(rawContent: String, underlyingError: (any Error)? = nil, debugDescription: String) {
            self.rawContent = rawContent
            self.underlyingError = underlyingError
            self.debugDescription = debugDescription
        }

        public var errorDescription: String? {
            "Failed to parse generated content."
        }
    }

    public init(kind: Kind, id: GenerationID? = nil) {
        stored = kind
        self.id = id
        complete = true
    }

    public var kind: Kind {
        stored
    }

    /// A whole number that is written out again digit for digit.
    init(integer: Int) {
        self.init(kind: .number(Double(integer)))
        exactInteger = integer
    }
}

extension GeneratedContent: CustomDebugStringConvertible {
    public var debugDescription: String {
        compact
    }

    /// JSON without spaces, the slashes escaped, as a content is printed for finding faults.
    private var compact: String {
        switch stored {
        case .string(let value): jsonQuoted(value).replacingOccurrences(of: "/", with: "\\/")
        case .array(let elements): "[" + elements.map { $0.compact }.joined(separator: ",") + "]"
        case .structure(let properties, let keys):
            "{" + keys.compactMap { key in
                properties[key].map { jsonQuoted(key) + ":" + $0.compact }
            }.joined(separator: ",") + "}"
        default: jsonString
        }
    }
}

extension GeneratedContent {
    public static var generationSchema: GenerationSchema {
        GenerationSchema(node: .anything, name: "GeneratedContent")
    }

    public init(_ content: GeneratedContent) throws {
        self = content
    }

    public var generatedContent: GeneratedContent {
        self
    }

    public init(
        properties: KeyValuePairs<String, any ConvertibleToGeneratedContent>, id: GenerationID? = nil
    ) {
        var values: [String: GeneratedContent] = [:]
        var keys: [String] = []
        for (key, value) in properties {
            if values[key] == nil {
                keys.append(key)
            }
            values[key] = value.generatedContent
        }
        self.init(kind: .structure(properties: values, orderedKeys: keys), id: id)
    }

    public init<S>(
        properties: S, id: GenerationID? = nil,
        uniquingKeysWith combine: (GeneratedContent, GeneratedContent) throws -> some ConvertibleToGeneratedContent
    ) rethrows where S: Sequence, S.Element == (String, any ConvertibleToGeneratedContent) {
        var values: [String: GeneratedContent] = [:]
        var keys: [String] = []
        for (key, value) in properties {
            if let earlier = values[key] {
                values[key] = try combine(earlier, value.generatedContent).generatedContent
            } else {
                keys.append(key)
                values[key] = value.generatedContent
            }
        }
        self.init(kind: .structure(properties: values, orderedKeys: keys), id: id)
    }

    public init<S>(elements: S, id: GenerationID? = nil)
    where S: Sequence, S.Element == any ConvertibleToGeneratedContent {
        self.init(kind: .array(elements.map { $0.generatedContent }), id: id)
    }

    public init(_ value: some ConvertibleToGeneratedContent) {
        self = value.generatedContent
    }

    public init(_ value: some ConvertibleToGeneratedContent, id: GenerationID) {
        self = value.generatedContent
        self.id = id
    }

    public init(json: String) throws {
        do {
            let (content, whole) = try PartialJSON.read(json)
            self = content
            complete = whole
        } catch let failure as PartialJSON.Failure {
            let reason = json.isEmpty
                ? "Failed to convert text into GeneratedContent"
                : "Encountered content that cannot be completed into valid JSON"
            throw ParsingError(
                rawContent: json, underlyingError: failure, debugDescription: reason + "\nText: " + json)
        }
    }

    public var jsonString: String {
        switch stored {
        case .null: "null"
        case .bool(let value): value ? "true" : "false"
        case .number(let value): exactInteger.map { String($0) } ?? jsonNumber(value)
        case .string(let value): jsonQuoted(value)
        case .array(let elements): "[" + elements.map { $0.jsonString }.joined(separator: ", ") + "]"
        case .structure(let properties, let keys):
            "{" + keys.compactMap { key in
                properties[key].map { jsonQuoted(key) + ": " + $0.jsonString }
            }.joined(separator: ", ") + "}"
        }
    }

    public var isComplete: Bool {
        guard complete else { return false }
        switch stored {
        case .array(let elements): return elements.allSatisfy { $0.isComplete }
        case .structure(let properties, _): return properties.values.allSatisfy { $0.isComplete }
        default: return true
        }
    }

    public func value<Value>(_ type: Value.Type = Value.self) throws -> Value
    where Value: ConvertibleFromGeneratedContent {
        try Value(self)
    }

    public func value<Value>(_ type: Value.Type = Value.self, forProperty property: String) throws -> Value
    where Value: ConvertibleFromGeneratedContent {
        guard let found = try parts()[property] else {
            throw mismatch("GeneratedContent does not contain a property '\(property)'.")
        }
        return try Value(found)
    }

    public func value<Value>(_ type: Value?.Type = Value?.self, forProperty property: String) throws -> Value?
    where Value: ConvertibleFromGeneratedContent {
        guard let found = try parts()[property], found.kind != .null else { return nil }
        return try Value(found)
    }

    private func parts() throws -> [String: GeneratedContent] {
        guard case .structure(let properties, _) = stored else {
            throw mismatch("GeneratedContent does not contain properties.")
        }
        return properties
    }

    func mismatch(_ reason: String) -> ParsingError {
        ParsingError(rawContent: jsonString, debugDescription: reason + "\nContent: " + jsonString)
    }
}
