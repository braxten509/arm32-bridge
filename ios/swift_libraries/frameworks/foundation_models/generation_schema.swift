// The description of what a model may write, and its JSON Schema form.
//
// Used by generable types, tools and requests for structured answers.
// Uses generated content for reading and writing the JSON.
//
// Main parts, in order: the schema's tree, the schema and its properties, its building, errors, coding.

import Foundation

struct SchemaField: Sendable {
    var name: String
    var description: String?
    var node: SchemaNode
    var isOptional: Bool
}

indirect enum SchemaNode: Sendable {
    case null
    case anything
    case boolean
    case string(choices: [String]?, pattern: String?)
    case integer(minimum: Int?, maximum: Int?)
    case number(minimum: Double?, maximum: Double?)
    case array(item: SchemaNode, minimum: Int?, maximum: Int?)
    case object(name: String, description: String?, fields: [SchemaField], explicitNil: Bool)
    case anyOf(name: String, description: String?, choices: [SchemaNode])
    case reference(String)

    /// The name under which this node is kept when others refer to it.
    var title: String? {
        switch self {
        case .object(let name, _, _, _), .anyOf(let name, _, _): name
        default: nil
        }
    }
}

public struct GenerationSchema: Sendable {
    var node: SchemaNode
    var definitions: [String: SchemaNode]
    public var name: String

    init(node: SchemaNode, name: String, definitions: [String: SchemaNode] = [:]) {
        self.node = node
        self.name = name
        self.definitions = definitions
    }

    static func listing(_ item: GenerationSchema, minimum: Int?, maximum: Int?) -> GenerationSchema {
        GenerationSchema(
            node: .array(item: item.node, minimum: minimum, maximum: maximum), name: "Array<\(item.name)>",
            definitions: item.definitions)
    }

    public struct Property: Sendable {
        var field: SchemaField
        var definitions: [String: SchemaNode]

        public init<Value>(
            name: String, description: String? = nil, type: Value.Type, guides: [GenerationGuide<Value>] = []
        ) where Value: Generable {
            let schema = guided(Value.generationSchema, guides.map { $0.rule })
            field = SchemaField(name: name, description: description, node: schema.node, isOptional: false)
            definitions = schema.definitions
        }

        public init<Value>(
            name: String, description: String? = nil, type: Value?.Type, guides: [GenerationGuide<Value>] = []
        ) where Value: Generable {
            let schema = guided(Value.generationSchema, guides.map { $0.rule })
            field = SchemaField(name: name, description: description, node: schema.node, isOptional: true)
            definitions = schema.definitions
        }

        public init<RegexOutput>(
            name: String, description: String? = nil, type: String.Type, guides: [Regex<RegexOutput>] = []
        ) {
            // A compiled expression can't be turned back into its spelling, so only the type is told.
            field = SchemaField(
                name: name, description: description, node: .string(choices: nil, pattern: nil), isOptional: false)
            definitions = [:]
        }

        public init<RegexOutput>(
            name: String, description: String? = nil, type: String?.Type, guides: [Regex<RegexOutput>] = []
        ) {
            field = SchemaField(
                name: name, description: description, node: .string(choices: nil, pattern: nil), isOptional: true)
            definitions = [:]
        }
    }

    private static func object(
        _ type: any Generable.Type, _ description: String?, _ explicitNil: Bool, _ properties: [Property]
    ) -> GenerationSchema {
        let name = schemaName(of: type)
        var definitions: [String: SchemaNode] = [:]
        for property in properties {
            definitions.merge(property.definitions) { first, _ in first }
        }
        let node = SchemaNode.object(
            name: name, description: description, fields: properties.map { $0.field }, explicitNil: explicitNil)
        return GenerationSchema(node: node, name: name, definitions: definitions)
    }

    public init(type: any Generable.Type, description: String? = nil, properties: [Property]) {
        self = GenerationSchema.object(type, description, false, properties)
    }

    public init(
        type: any Generable.Type, description: String? = nil,
        representNilExplicitlyInGeneratedContent explicitNil: Bool, properties: [Property]
    ) {
        self = GenerationSchema.object(type, description, explicitNil, properties)
    }

    public init(type: any Generable.Type, description: String? = nil, anyOf choices: [String]) {
        let name = schemaName(of: type)
        let node = SchemaNode.anyOf(
            name: name, description: description, choices: [.string(choices: choices, pattern: nil)])
        self.init(node: node, name: name)
    }

    public init(type: any Generable.Type, description: String? = nil, anyOf types: [any Generable.Type]) {
        let name = schemaName(of: type)
        let schemas = types.map { $0.generationSchema }
        var definitions: [String: SchemaNode] = [:]
        for schema in schemas {
            definitions.merge(schema.definitions) { first, _ in first }
        }
        let node = SchemaNode.anyOf(name: name, description: description, choices: schemas.map { $0.node })
        self.init(node: node, name: name, definitions: definitions)
    }

    public init(root: DynamicGenerationSchema, dependencies: [DynamicGenerationSchema]) throws {
        var definitions: [String: SchemaNode] = [:]
        for dependency in dependencies {
            let name = dependency.node.title ?? "\(definitions.count)"
            if definitions[name] != nil || name == root.node.title {
                throw SchemaError.duplicateType(
                    schema: root.node.title, type: name,
                    context: .init(debugDescription: "Duplicate type \(name) in schema \(root.node.title ?? "")"))
            }
            definitions[name] = dependency.node
        }
        var known = definitions
        if let title = root.node.title {
            known[title] = root.node
        }
        for node in [root.node] + dependencies.map({ $0.node }) {
            try GenerationSchema.check(node, known: known, inside: root.node.title ?? "root")
        }
        for dependency in [root] + dependencies {
            definitions.merge(dependency.nested) { first, _ in first }
        }
        self.init(node: root.node, name: root.node.title ?? "root", definitions: definitions)
    }

    private static func check(_ node: SchemaNode, known: [String: SchemaNode], inside: String) throws {
        switch node {
        case .object(let name, _, let fields, _):
            var seen: Set<String> = []
            for field in fields {
                if !seen.insert(field.name).inserted {
                    throw SchemaError.duplicateProperty(
                        schema: name, property: field.name,
                        context: .init(debugDescription: "Duplicate property \(field.name) in schema \(name)"))
                }
                try check(field.node, known: known, inside: name)
            }
        case .anyOf(let name, _, let choices):
            let isEmpty = choices.isEmpty || choices.contains { choice in
                if case .string(let texts?, _) = choice { return texts.isEmpty }
                return false
            }
            if isEmpty {
                throw SchemaError.emptyTypeChoices(
                    schema: name, context: .init(debugDescription: "\(name) has no type choices"))
            }
            for choice in choices {
                try check(choice, known: known, inside: name)
            }
        case .array(let item, _, _):
            try check(item, known: known, inside: inside)
        case .reference(let name):
            if known[name] == nil {
                throw SchemaError.undefinedReferences(
                    schema: inside, references: [name],
                    context: .init(debugDescription: "Undefined types: [\(name)]"))
            }
        default:
            break
        }
    }

    public enum SchemaError: Error, LocalizedError {
        case duplicateType(schema: String?, type: String, context: Context)
        case duplicateProperty(schema: String, property: String, context: Context)
        case emptyTypeChoices(schema: String, context: Context)
        case undefinedReferences(schema: String?, references: [String], context: Context)

        public struct Context: Sendable {
            public let debugDescription: String

            public init(debugDescription: String) {
                self.debugDescription = debugDescription
            }
        }

        public var errorDescription: String? {
            switch self {
            case .duplicateType(let schema, let type, _):
                "\(schema ?? "Schema") contains two or more types named \(type)"
            case .duplicateProperty(let schema, let property, _):
                "\(schema) contains two or more properties named \(property)"
            case .emptyTypeChoices(let schema, _):
                "\(schema) contains no type choices"
            case .undefinedReferences(let schema, let references, _):
                "\(schema ?? "Schema") contains undefined references: [\(references.joined(separator: ", "))]"
            }
        }

        public var recoverySuggestion: String? {
            switch self {
            case .duplicateType: "Give every type its own name."
            case .duplicateProperty: "Give every property its own name."
            case .emptyTypeChoices: "Give at least one choice."
            case .undefinedReferences: "Pass every referenced type as a dependency."
            }
        }
    }
}

/// The name a type is known by in a schema: its own name without the modules around it.
func schemaName(of type: Any.Type) -> String {
    String(describing: type)
}

extension GenerationSchema: CustomDebugStringConvertible {
    public var debugDescription: String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        return (try? encoder.encode(self)).map { String(decoding: $0, as: UTF8.self) } ?? name
    }
}

extension GenerationSchema: Codable {
    public init(from decoder: any Decoder) throws {
        let value = try JSONValue(from: decoder)
        let content = value.content
        var definitions: [String: SchemaNode] = [:]
        if case .structure(let properties, _) = content.kind, let found = properties["$defs"],
            case .structure(let named, _) = found.kind {
            for (name, part) in named {
                definitions[name] = try SchemaNode.read(part)
            }
        }
        let node = try SchemaNode.read(content)
        self.init(node: node, name: node.title ?? "root", definitions: definitions)
    }

    public func encode(to encoder: any Encoder) throws {
        try JSONValue(encoded()).encode(to: encoder)
    }

    /// The JSON Schema form as content, keys in the order a reader expects.
    func encoded() -> GeneratedContent {
        var parts = node.encoded(isRoot: true)
        if !definitions.isEmpty {
            let names = definitions.keys.sorted()
            var encodedDefinitions: [String: GeneratedContent] = [:]
            for name in names {
                encodedDefinitions[name] = definitions[name]?.encoded().content
            }
            parts.add("$defs", OrderedParts(keys: names, values: encodedDefinitions).content)
        }
        return parts.content
    }
}
