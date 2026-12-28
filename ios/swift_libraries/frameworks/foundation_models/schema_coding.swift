// The JSON Schema writing and reading of a schema's tree, through generated content.
//
// Used by generation schemas when encoded, decoded or printed.
// Uses generated content and Swift's coding containers.
//
// Main parts, in order: named parts in order, the tree written, the tree read, then any JSON as Codable.

import Foundation

struct OrderedParts {
    var keys: [String] = []
    var values: [String: GeneratedContent] = [:]

    mutating func add(_ key: String, _ value: GeneratedContent) {
        if values[key] == nil {
            keys.append(key)
        }
        values[key] = value
    }

    mutating func add(_ key: String, _ text: String) {
        add(key, GeneratedContent(kind: .string(text)))
    }

    var content: GeneratedContent {
        GeneratedContent(kind: .structure(properties: values, orderedKeys: keys))
    }
}

private func texts(_ values: [String]) -> GeneratedContent {
    GeneratedContent(kind: .array(values.map { GeneratedContent(kind: .string($0)) }))
}

private func numberContent(_ value: Double) -> GeneratedContent {
    GeneratedContent(kind: .number(value))
}

extension SchemaNode {
    func encoded(isRoot: Bool = false) -> OrderedParts {
        var parts = OrderedParts()
        switch self {
        case .null:
            parts.add("type", "null")
        case .anything:
            // Any JSON value: each kind, objects and lists holding the same again.
            var itself = OrderedParts()
            itself.add("$ref", "#")
            var object = OrderedParts()
            object.add("type", "object")
            object.add("additionalProperties", itself.content)
            var list = OrderedParts()
            list.add("type", "array")
            list.add("items", itself.content)
            let plain = ["boolean", "number", "string"].map { kind in
                var one = OrderedParts()
                one.add("type", kind)
                return one.content
            }
            parts.add("anyOf", GeneratedContent(kind: .array([object.content, list.content] + plain)))
            parts.add("description", "Any legal JSON")
            parts.add("title", "GeneratedContent")
        case .boolean:
            parts.add("type", "boolean")
        case .string(let choices, let pattern):
            parts.add("type", "string")
            if let choices { parts.add("enum", texts(choices)) }
            if let pattern { parts.add("pattern", pattern) }
        case .integer(let minimum, let maximum):
            parts.add("type", "integer")
            if let minimum { parts.add("minimum", GeneratedContent(integer: minimum)) }
            if let maximum { parts.add("maximum", GeneratedContent(integer: maximum)) }
        case .number(let minimum, let maximum):
            parts.add("type", "number")
            if let minimum { parts.add("minimum", numberContent(minimum)) }
            if let maximum { parts.add("maximum", numberContent(maximum)) }
        case .array(let item, let minimum, let maximum):
            parts.add("type", "array")
            parts.add("items", item.encoded().content)
            if let minimum { parts.add("minItems", GeneratedContent(integer: minimum)) }
            if let maximum { parts.add("maxItems", GeneratedContent(integer: maximum)) }
        case .object(let name, let description, let fields, _):
            parts.add("type", "object")
            parts.add("title", name)
            if let description { parts.add("description", description) }
            var properties = OrderedParts()
            for field in fields {
                var one = field.node.encoded()
                if let description = field.description { one.add("description", description) }
                properties.add(field.name, one.content)
            }
            parts.add("properties", properties.content)
            parts.add("required", texts(fields.filter { !$0.isOptional }.map { $0.name }))
            parts.add("additionalProperties", GeneratedContent(kind: .bool(false)))
            parts.add("x-order", texts(fields.map { $0.name }))
        case .anyOf(let name, let description, let choices):
            // A choice of words inside another schema goes without its name.
            var isWords = false
            if choices.count == 1, case .string(.some, _) = choices[0] { isWords = true }
            if isRoot || !isWords { parts.add("title", name) }
            if let description { parts.add("description", description) }
            if choices.count == 1, case .string(let only?, _) = choices[0] {
                parts.add("type", "string")
                parts.add("enum", texts(only))
            } else {
                parts.add("anyOf", GeneratedContent(kind: .array(choices.map { $0.encoded().content })))
            }
        case .reference(let name):
            parts.add("$ref", "#/$defs/" + name)
        }
        return parts
    }

    /// The schema a JSON form stands for; bounds that no whole number can hold are refused.
    static func read(_ content: GeneratedContent) throws -> SchemaNode {
        guard case .structure(let parts, _) = content.kind else { return .anything }
        func text(_ key: String) -> String? {
            if case .string(let value)? = parts[key]?.kind { return value }
            return nil
        }
        func numeric(_ key: String) -> Double? {
            if case .number(let value)? = parts[key]?.kind { return value }
            return nil
        }
        func whole(_ key: String, atLeast lowest: Int = .min) throws -> Int? {
            guard let found = parts[key] else { return nil }
            if case .number(let value) = found.kind, let number = found.exactInteger ?? Int(exactly: value),
                number >= lowest {
                return number
            }
            let reason = "The schema's \(key) is not a whole number in range."
            throw DecodingError.dataCorrupted(DecodingError.Context(codingPath: [], debugDescription: reason))
        }
        func list(_ key: String) -> [GeneratedContent]? {
            if case .array(let values)? = parts[key]?.kind { return values }
            return nil
        }
        func strings(_ key: String) -> [String]? {
            list(key)?.compactMap { item in
                if case .string(let value) = item.kind { return value }
                return nil
            }
        }
        if let reference = text("$ref") {
            return .reference(String(reference.split(separator: "/").last ?? ""))
        }
        let title = text("title") ?? "root"
        if title == "GeneratedContent", list("anyOf") != nil {
            return .anything
        }
        if let choices = list("anyOf") {
            return .anyOf(name: title, description: text("description"), choices: try choices.map { try read($0) })
        }
        switch text("type") {
        case "null": return .null
        case "boolean": return .boolean
        case "string":
            if let choices = strings("enum") {
                return .anyOf(
                    name: title, description: text("description"),
                    choices: [.string(choices: choices, pattern: nil)])
            }
            return .string(choices: strings("enum"), pattern: text("pattern"))
        case "integer":
            return .integer(minimum: try whole("minimum"), maximum: try whole("maximum"))
        case "number": return .number(minimum: numeric("minimum"), maximum: numeric("maximum"))
        case "array":
            let item = try parts["items"].map { try read($0) } ?? .anything
            return .array(
                item: item, minimum: try whole("minItems", atLeast: 0), maximum: try whole("maxItems", atLeast: 0))
        case "object":
            let required = Set(strings("required") ?? [])
            var fields: [SchemaField] = []
            if let found = parts["properties"], case .structure(let properties, let keys) = found.kind {
                for name in strings("x-order") ?? keys {
                    guard let property = properties[name] else { continue }
                    var description: String?
                    if case .structure(let inner, _) = property.kind,
           case .string(let value)? = inner["description"]?.kind {
                        description = value
                    }
                    fields.append(
                        SchemaField(
                            name: name, description: description, node: try read(property),
                            isOptional: !required.contains(name)))
                }
            }
            return .object(name: title, description: text("description"), fields: fields, explicitNil: false)
        default:
            return .anything
        }
    }
}

private struct AnyName: CodingKey {
    var stringValue: String
    var intValue: Int?

    init(stringValue: String) {
        self.stringValue = stringValue
    }

    init?(intValue: Int) {
        stringValue = "\(intValue)"
        self.intValue = intValue
    }
}

/// Any JSON value as a Codable, keeping generated content's order of names.
struct JSONValue: Codable {
    let content: GeneratedContent

    init(_ content: GeneratedContent) {
        self.content = content
    }

    init(from decoder: any Decoder) throws {
        if let keyed = try? decoder.container(keyedBy: AnyName.self) {
            var parts = OrderedParts()
            for key in keyed.allKeys.sorted(by: { $0.stringValue < $1.stringValue }) {
                parts.add(key.stringValue, try keyed.decode(JSONValue.self, forKey: key).content)
            }
            content = parts.content
            return
        }
        if var unkeyed = try? decoder.unkeyedContainer() {
            var elements: [GeneratedContent] = []
            while !unkeyed.isAtEnd {
                elements.append(try unkeyed.decode(JSONValue.self).content)
            }
            content = GeneratedContent(kind: .array(elements))
            return
        }
        let single = try decoder.singleValueContainer()
        if single.decodeNil() {
            content = GeneratedContent(kind: .null)
        } else if let value = try? single.decode(Bool.self) {
            content = GeneratedContent(kind: .bool(value))
        } else if let value = try? single.decode(Int.self) {
            content = GeneratedContent(integer: value)
        } else if let value = try? single.decode(Double.self) {
            content = GeneratedContent(kind: .number(value))
        } else {
            content = GeneratedContent(kind: .string(try single.decode(String.self)))
        }
    }

    func encode(to encoder: any Encoder) throws {
        switch content.kind {
        case .null:
            var single = encoder.singleValueContainer()
            try single.encodeNil()
        case .bool(let value):
            var single = encoder.singleValueContainer()
            try single.encode(value)
        case .number(let value):
            var single = encoder.singleValueContainer()
            if let exact = content.exactInteger {
                try single.encode(exact)
            } else if value == value.rounded(), abs(value) < 9.0e15 {
                try single.encode(Int64(value))
            } else {
                try single.encode(value)
            }
        case .string(let value):
            var single = encoder.singleValueContainer()
            try single.encode(value)
        case .array(let elements):
            var unkeyed = encoder.unkeyedContainer()
            for element in elements {
                try unkeyed.encode(JSONValue(element))
            }
        case .structure(let properties, let keys):
            var keyed = encoder.container(keyedBy: AnyName.self)
            for key in keys {
                guard let value = properties[key] else { continue }
                try keyed.encode(JSONValue(value), forKey: AnyName(stringValue: key))
            }
        }
    }
}
