// A property of an entity: what every kind shares, plain attributes, their options and composite ones.
//
// Used by the schema, the model classes' metadata and managed_model.swift.
// Uses Foundation's value transformers.
//
// Main parts, in order: the shared protocol, attributes, their options, and composite attributes.

import Foundation

public protocol SchemaProperty: Decodable, Encodable, Hashable {
    var name: String { get set }
    var originalName: String { get set }
    var valueType: any Any.Type { get set }
    var isAttribute: Bool { get }
    var isRelationship: Bool { get }
    var isTransient: Bool { get }
    var isOptional: Bool { get }
    var isUnique: Bool { get }
}

extension SchemaProperty {
    public var isAttribute: Bool { false }
    /// False for a relationship too (asked Apple's).
    public var isRelationship: Bool { false }
    public var isTransient: Bool { false }
    public var isOptional: Bool { valueType is any OptionalType.Type }
}

extension Schema {
    public class Attribute: SchemaProperty, CustomDebugStringConvertible {
        public var name: String
        public var originalName: String
        public var options: [Schema.Attribute.Option]
        public var valueType: any Any.Type
        public var defaultValue: Any?
        public var isOptional: Bool
        public var hashModifier: String?

        public struct Option {
            enum Choice: Hashable {
                case unique, externalStorage, allowsCloudEncryption, preserveValueOnDeletion, ephemeral, spotlight
                case codable
                case transformable(String)
            }

            let choice: Choice

            public static var unique: Option { Option(choice: .unique) }

            public static func transformable(by transformerType: ValueTransformer.Type) -> Option {
                let name = NSStringFromClass(transformerType)
                if ValueTransformer(forName: NSValueTransformerName(name)) == nil {
                    ValueTransformer.setValueTransformer(transformerType.init(), forName: NSValueTransformerName(name))
                }
                return Option(choice: .transformable(name))
            }

            public static func transformable(by transformerName: String) -> Option {
                Option(choice: .transformable(transformerName))
            }

            public static var externalStorage: Option { Option(choice: .externalStorage) }
            public static var allowsCloudEncryption: Option { Option(choice: .allowsCloudEncryption) }
            public static var preserveValueOnDeletion: Option { Option(choice: .preserveValueOnDeletion) }
            public static var ephemeral: Option { Option(choice: .ephemeral) }
            public static var spotlight: Option { Option(choice: .spotlight) }
            public static var codable: Option { Option(choice: .codable) }
        }

        public init(_ options: Schema.Attribute.Option..., originalName: String? = nil, hashModifier: String? = nil) {
            name = ""
            self.originalName = originalName ?? ""
            self.options = options
            valueType = Any.self
            defaultValue = nil
            isOptional = false
            self.hashModifier = hashModifier
        }

        public init(
            name: String, originalName: String? = nil, options: [Schema.Attribute.Option] = [], valueType: any Any.Type,
            defaultValue: Any? = nil, hashModifier: String? = nil
        ) {
            self.name = name
            self.originalName = originalName ?? ""
            self.options = options
            self.valueType = valueType
            self.defaultValue = defaultValue
            isOptional = valueType is any OptionalType.Type
            self.hashModifier = hashModifier
        }

        private enum CodingKeys: String, CodingKey {
            case name, originalName, options, valueTypeName, isOptional, hashModifier
        }

        public required init(from decoder: any Decoder) throws {
            let values = try decoder.container(keyedBy: CodingKeys.self)
            name = try values.decode(String.self, forKey: .name)
            originalName = try values.decode(String.self, forKey: .originalName)
            options = try values.decode([Schema.Attribute.Option].self, forKey: .options)
            let typeName = try values.decode(String.self, forKey: .valueTypeName)
            valueType = TypeNames.type(named: typeName)
            defaultValue = nil
            isOptional = try values.decode(Bool.self, forKey: .isOptional)
            hashModifier = try values.decodeIfPresent(String.self, forKey: .hashModifier)
        }

        public func encode(to encoder: any Encoder) throws {
            var values = encoder.container(keyedBy: CodingKeys.self)
            try values.encode(name, forKey: .name)
            try values.encode(originalName, forKey: .originalName)
            try values.encode(options, forKey: .options)
            try values.encode(TypeNames.name(of: valueType), forKey: .valueTypeName)
            try values.encode(isOptional, forKey: .isOptional)
            if !(self is Schema.CompositeAttribute) { try values.encode(hashModifier, forKey: .hashModifier) }
        }

        public static func == (lhs: Schema.Attribute, rhs: Schema.Attribute) -> Bool {
            lhs === rhs || (lhs.name == rhs.name && lhs.originalName == rhs.originalName && lhs.options == rhs.options
                && TypeNames.name(of: lhs.valueType) == TypeNames.name(of: rhs.valueType)
                && lhs.isOptional == rhs.isOptional && lhs.hashModifier == rhs.hashModifier)
        }

        public func hash(into hasher: inout Hasher) {
            hasher.combine(name)
            hasher.combine(options)
        }

        public var hashValue: Int {
            var hasher = Hasher()
            hash(into: &hasher)
            return hasher.finalize()
        }

        public var isAttribute: Bool { true }
        public var isRelationship: Bool { false }
        /// Apple's says no even for an ephemeral attribute, which the store's model does mark transient.
        public var isTransient: Bool { false }
        var isEphemeral: Bool { options.contains { $0.choice == .ephemeral } }
        public var isUnique: Bool { options.contains { $0.choice == .unique } }
        public var isTransformable: Bool { transformerName != nil }
        public var isCodable: Bool { options.contains { $0.choice == .codable } }

        var transformerName: String? {
            for option in options {
                if case .transformable(let name) = option.choice { return name }
            }
            return nil
        }

        public var debugDescription: String {
            "Attribute - " + summary + ", hashModifier: \(String(describing: hashModifier))"
        }

        var summary: String {
            let value = ValueConversion.flattened(defaultValue).map { String(describing: $0) } ?? "nil"
            let listed = options.map(\.debugDescription).joined(separator: ", ")
            return "name: \(name), options: [\(listed)], valueType: \(valueType), defaultValue: \(value)"
        }

        /// Its lines in a schema's description, at `indent`.
        func lines(_ indent: String) -> [String] {
            [indent + debugDescription]
        }
    }

    final public class CompositeAttribute: Schema.Attribute {
        final public var properties: [Schema.Attribute] = []

        public override init(
            name: String, originalName: String? = nil, options: [Schema.Attribute.Option] = [], valueType: any Any.Type,
            defaultValue: Any? = nil, hashModifier: String? = nil
        ) {
            super.init(
                name: name, originalName: originalName, options: options, valueType: valueType,
                defaultValue: defaultValue, hashModifier: hashModifier)
        }

        public override init(
            _ options: Schema.Attribute.Option..., originalName: String? = nil, hashModifier: String? = nil
        ) {
            super.init(
                name: "", originalName: originalName, options: options, valueType: Any.self,
                hashModifier: hashModifier)
        }

        private enum CompositeKeys: String, CodingKey {
            case properties
        }

        public required init(from decoder: any Decoder) throws {
            properties = try decoder.container(keyedBy: CompositeKeys.self)
                .decode([Schema.Attribute].self, forKey: .properties)
            try super.init(from: decoder)
        }

        public override final func encode(to encoder: any Encoder) throws {
            try super.encode(to: encoder)
            var values = encoder.container(keyedBy: CompositeKeys.self)
            try values.encode(properties, forKey: .properties)
        }

        public static func == (lhs: Schema.CompositeAttribute, rhs: Schema.CompositeAttribute) -> Bool {
            (lhs as Schema.Attribute) == (rhs as Schema.Attribute) && lhs.properties == rhs.properties
        }

        public override final var debugDescription: String {
            lines("").joined(separator: "\n")
        }

        /// Apple's indents the parts alike at every depth.
        override final func lines(_ indent: String) -> [String] {
            [indent + "CompositeAttribute - " + summary, "      Properties:"]
                + properties.flatMap { $0.lines("        ") }
        }
    }
}

extension Schema.Attribute.Option: Codable {
    static let simple: [String: Choice] = [
        "unique": .unique, "externalStorage": .externalStorage, "allowsCloudEncryption": .allowsCloudEncryption,
        "preserveValueOnDeletion": .preserveValueOnDeletion, "ephemeral": .ephemeral, "spotlight": .spotlight,
        "codable": .codable,
    ]

    /// Apple's flags, its own spelling of the last one included.
    private enum CodingKeys: String, CodingKey {
        case allowsCloudEncryption = "_allowsCloudEncryption"
        case isTransformable = "_isTransformable"
        case isUnique = "_isUnique"
        case spotlight = "_spotlight"
        case storeExternally = "_storeExternally"
        case tombstone = "_tombstone"
        case transformerName = "_tranformableName"
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        let flag: (CodingKeys) -> Bool = { (try? values.decode(Bool.self, forKey: $0)) ?? false }
        if flag(.isTransformable) {
            choice = .transformable(try values.decode(String.self, forKey: .transformerName))
        } else if flag(.isUnique) {
            choice = .unique
        } else if flag(.storeExternally) {
            choice = .externalStorage
        } else if flag(.allowsCloudEncryption) {
            choice = .allowsCloudEncryption
        } else if flag(.spotlight) {
            choice = .spotlight
        } else if flag(.tombstone) {
            choice = .preserveValueOnDeletion
        } else {
            choice = .ephemeral
        }
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        var transformer: String?
        if case .transformable(let name) = choice { transformer = name }
        try values.encode(choice == .allowsCloudEncryption, forKey: .allowsCloudEncryption)
        try values.encode(transformer != nil, forKey: .isTransformable)
        try values.encode(choice == .unique, forKey: .isUnique)
        try values.encode(choice == .spotlight, forKey: .spotlight)
        try values.encode(choice == .externalStorage, forKey: .storeExternally)
        try values.encode(choice == .preserveValueOnDeletion, forKey: .tombstone)
        try values.encode(transformer, forKey: .transformerName)
    }
}

extension Schema.Attribute.Option: Hashable {
    public static func == (lhs: Schema.Attribute.Option, rhs: Schema.Attribute.Option) -> Bool {
        lhs.choice == rhs.choice
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(choice)
    }

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

extension Schema.Attribute.Option: CustomDebugStringConvertible {
    public var debugDescription: String {
        if case .transformable(let name) = choice { return "transformable: \(name)" }
        return Self.simple.first { $0.value == choice }?.key ?? ""
    }
}

extension Schema.Attribute: @unchecked Sendable {}

extension Schema.Attribute.Option: Sendable {}

extension Schema.CompositeAttribute: @unchecked Sendable {}
