// One entity of a schema: its properties, its family and what has to be different between its objects.
//
// Used by schema.swift, schema_building.swift and managed_model.swift.
// Uses the property kinds of schema_properties.swift and schema_relationship.swift.
//
// Main parts, in order: the entity, its lists by name, comparing, and coding.

import Foundation

extension Schema {
    final public class Entity: Codable, Hashable, CustomDebugStringConvertible {
        final public var name: String
        final public var subentities: Set<Schema.Entity> = []
        final public var superentityName: String?
        private weak var parent: Schema.Entity?
        private var own: [any SchemaProperty] = []
        private var passedDown: [any SchemaProperty] = []

        final public var attributes: Set<Schema.Attribute> = []
        final public var relationships: Set<Schema.Relationship> = []
        final public var attributesByName: [String: Schema.Attribute] = [:]
        final public var relationshipsByName: [String: Schema.Relationship] = [:]
        final public var storedPropertiesByName: [String: any SchemaProperty] = [:]
        final public var inheritedPropertiesByName: [String: any SchemaProperty] = [:]
        final public var uniquenessConstraints: [[String]] = []
        final public var indices: [[String]] = []

        final public var superentity: Schema.Entity? {
            get { parent }
            set {
                parent = newValue
                if let newValue { superentityName = newValue.name }
            }
        }

        final public var storedProperties: [any SchemaProperty] {
            get { own }
            set {
                own = newValue
                rebuild()
            }
        }

        final public var inheritedProperties: [any SchemaProperty] {
            get { passedDown }
            set {
                passedDown = newValue
                rebuild()
            }
        }

        final public var properties: [any SchemaProperty] { passedDown + own }

        public init(_ name: String) {
            self.name = name
        }

        public init(_ name: String, subentities: Schema.Entity..., properties: any SchemaProperty...) {
            self.name = name
            self.subentities = Set(subentities)
            own = properties
            rebuild()
            for child in subentities {
                child.superentity = self
                child.inheritedProperties = self.properties
            }
        }

        public init(_ name: String, properties: any SchemaProperty...) {
            self.name = name
            own = properties
            rebuild()
        }

        /// Attributes, relationships and constraints follow from the properties.
        private func rebuild() {
            let all = passedDown + own
            attributes = Set(all.compactMap { $0 as? Schema.Attribute })
            relationships = Set(all.compactMap { $0 as? Schema.Relationship })
            attributesByName = Dictionary(attributes.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
            relationshipsByName = Dictionary(
                relationships.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
            storedPropertiesByName = Dictionary(own.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
            inheritedPropertiesByName = Dictionary(
                passedDown.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
            for attribute in own.compactMap({ $0 as? Schema.Attribute }) where attribute.isUnique {
                if !uniquenessConstraints.contains([attribute.name]) { uniquenessConstraints.append([attribute.name]) }
            }
        }

        public static func == (lhs: Schema.Entity, rhs: Schema.Entity) -> Bool {
            lhs === rhs || (lhs.name == rhs.name && lhs.superentityName == rhs.superentityName
                && lhs.attributes == rhs.attributes && lhs.relationships == rhs.relationships
                && lhs.uniquenessConstraints == rhs.uniquenessConstraints && lhs.indices == rhs.indices)
        }

        final public func hash(into hasher: inout Hasher) {
            hasher.combine(name)
            hasher.combine(superentityName)
        }

        final public var hashValue: Int {
            var hasher = Hasher()
            hash(into: &hasher)
            return hasher.finalize()
        }

        final public var debugDescription: String {
            var lines = [
                " Entity - name: \(name)", "  superentity: \(superentityName ?? "")", "  subentities:",
            ]
            lines += subentities.map(\.name).sorted().map { "    \($0)" }
            lines.append("  storedProperties:")
            lines += own.flatMap(Self.lines)
            lines.append("  inheritedProperties:")
            lines += passedDown.flatMap(Self.lines)
            lines.append("  uniquenessConstraints:")
            lines += uniquenessConstraints.map { "    \($0)" }
            lines.append("  indices:")
            lines += indices.map { "    \($0)" }
            return lines.joined(separator: "\n")
        }

        private static func lines(of property: any SchemaProperty) -> [String] {
            if let attribute = property as? Schema.Attribute { return attribute.lines("    ") }
            return ["    " + String(reflecting: property)]
        }

        private enum CodingKeys: String, CodingKey {
            case name, superentityName, attributes, relationships, subentities
        }

        /// Reads either kind of attribute: a composite one is the one with parts.
        private struct AnyAttribute: Decodable {
            let attribute: Schema.Attribute

            private enum Keys: String, CodingKey {
                case properties
            }

            init(from decoder: any Decoder) throws {
                if try decoder.container(keyedBy: Keys.self).contains(.properties) {
                    attribute = try Schema.CompositeAttribute(from: decoder)
                } else {
                    attribute = try Schema.Attribute(from: decoder)
                }
            }
        }

        public init(from decoder: any Decoder) throws {
            let values = try decoder.container(keyedBy: CodingKeys.self)
            name = try values.decode(String.self, forKey: .name)
            superentityName = try values.decodeIfPresent(String.self, forKey: .superentityName)
            let attributes = try values.decode([AnyAttribute].self, forKey: .attributes).map(\.attribute)
            let links = try values.decode([Schema.Relationship].self, forKey: .relationships)
            own = (attributes as [any SchemaProperty]) + (links as [any SchemaProperty])
            rebuild()
        }

        final public func encode(to encoder: any Encoder) throws {
            var values = encoder.container(keyedBy: CodingKeys.self)
            try values.encode(name, forKey: .name)
            try values.encodeIfPresent(superentityName, forKey: .superentityName)
            try values.encode(own.compactMap { $0 as? Schema.Attribute }, forKey: .attributes)
            try values.encode(own.compactMap { $0 as? Schema.Relationship }, forKey: .relationships)
            try values.encode(subentities.map(\.name).sorted(), forKey: .subentities)
        }
    }
}

extension Schema.Entity: @unchecked Sendable {}
