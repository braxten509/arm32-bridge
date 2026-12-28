// A relationship from one entity to another: where it leads, what a delete does and its way back.
//
// Used by the schema, the model classes' metadata and managed_model.swift.
// Uses the shared property protocol of schema_properties.swift.
//
// Main parts, in order: the relationship, its delete rules and options, comparing, and coding.

import Foundation

extension Schema {
    final public class Relationship: SchemaProperty, CustomDebugStringConvertible {
        final public var name: String
        final public var originalName: String
        final public var keypath: AnyKeyPath?
        final public var options: [Schema.Relationship.Option]
        final public var valueType: any Any.Type
        final public var destination: String
        final public var deleteRule: Schema.Relationship.DeleteRule
        final public var inverseName: String?
        final public var inverseKeyPath: AnyKeyPath?
        final public var minimumModelCount: Int?
        final public var maximumModelCount: Int?
        final public var hashModifier: String?

        final public var isToOneRelationship: Bool {
            var type = valueType
            if let optional = type as? any OptionalType.Type { type = optional.wrappedType }
            return !(type is any ModelListType.Type)
        }

        public enum DeleteRule: String, Codable {
            case noAction
            case nullify
            case cascade
            case deny
        }

        public struct Option: Codable, Hashable, CustomDebugStringConvertible {
            let text: String

            init(text: String) {
                self.text = text
            }

            public static var unique: Option { Option(text: "unique") }

            public var debugDescription: String { text }

            public static func == (a: Option, b: Option) -> Bool { a.text == b.text }

            public func encode(to encoder: any Encoder) throws {
                var values = encoder.singleValueContainer()
                try values.encode(text)
            }

            public func hash(into hasher: inout Hasher) {
                hasher.combine(text)
            }

            public var hashValue: Int {
                var hasher = Hasher()
                hash(into: &hasher)
                return hasher.finalize()
            }

            public init(from decoder: any Decoder) throws {
                text = try decoder.singleValueContainer().decode(String.self)
            }
        }

        public init(
            _ options: Schema.Relationship.Option..., deleteRule: Schema.Relationship.DeleteRule = .nullify,
            minimumModelCount: Int? = 0, maximumModelCount: Int? = 0, originalName: String? = nil,
            inverse: AnyKeyPath? = nil, hashModifier: String? = nil
        ) {
            name = ""
            self.originalName = originalName ?? ""
            self.options = options
            valueType = Any.self
            destination = ""
            self.deleteRule = deleteRule
            inverseKeyPath = inverse
            self.minimumModelCount = minimumModelCount
            self.maximumModelCount = maximumModelCount
            self.hashModifier = hashModifier
        }

        private enum CodingKeys: String, CodingKey {
            case name, originalName, options, valueTypeName, destination, deleteRule, inverseName
            case minimumModelCount, maximumModelCount, hashModifier
        }

        public init(from decoder: any Decoder) throws {
            let values = try decoder.container(keyedBy: CodingKeys.self)
            name = try values.decode(String.self, forKey: .name)
            originalName = try values.decode(String.self, forKey: .originalName)
            options = try values.decode([Schema.Relationship.Option].self, forKey: .options)
            valueType = TypeNames.type(named: try values.decode(String.self, forKey: .valueTypeName))
            destination = try values.decode(String.self, forKey: .destination)
            deleteRule = try values.decode(Schema.Relationship.DeleteRule.self, forKey: .deleteRule)
            inverseName = try values.decodeIfPresent(String.self, forKey: .inverseName)
            minimumModelCount = try values.decodeIfPresent(Int.self, forKey: .minimumModelCount)
            maximumModelCount = try values.decodeIfPresent(Int.self, forKey: .maximumModelCount)
            hashModifier = try values.decodeIfPresent(String.self, forKey: .hashModifier)
        }

        final public func encode(to encoder: any Encoder) throws {
            var values = encoder.container(keyedBy: CodingKeys.self)
            try values.encode(name, forKey: .name)
            try values.encode(originalName, forKey: .originalName)
            try values.encode(options, forKey: .options)
            try values.encode(TypeNames.name(of: valueType), forKey: .valueTypeName)
            try values.encode(destination, forKey: .destination)
            try values.encode(deleteRule, forKey: .deleteRule)
            try values.encode(inverseName, forKey: .inverseName)
            try values.encode(minimumModelCount, forKey: .minimumModelCount)
            try values.encode(maximumModelCount, forKey: .maximumModelCount)
            try values.encode(hashModifier, forKey: .hashModifier)
        }

        final public var isUnique: Bool { options.contains(.unique) }
        final public var isAttribute: Bool { false }
        final public var isTransient: Bool { false }

        public static func == (lhs: Schema.Relationship, rhs: Schema.Relationship) -> Bool {
            lhs === rhs || (lhs.name == rhs.name && lhs.destination == rhs.destination
                && lhs.deleteRule == rhs.deleteRule && lhs.inverseName == rhs.inverseName
                && lhs.options == rhs.options && lhs.originalName == rhs.originalName
                && lhs.minimumModelCount == rhs.minimumModelCount && lhs.maximumModelCount == rhs.maximumModelCount
                && lhs.hashModifier == rhs.hashModifier)
        }

        final public func hash(into hasher: inout Hasher) {
            hasher.combine(name)
            hasher.combine(destination)
        }

        final public var debugDescription: String {
            let listed = options.map(\.debugDescription).joined(separator: ", ")
            return "Relationship - name: \(name), options: [\(listed)], valueType: \(valueType), "
                + "destination: \(destination), inverseName: \(inverseName ?? "nil"), "
                + "inverseKeypath: \(String(describing: inverseKeyPath))"
        }

        final public var hashValue: Int {
            var hasher = Hasher()
            hash(into: &hasher)
            return hasher.finalize()
        }
    }
}

extension Schema.Relationship: @unchecked Sendable {}
