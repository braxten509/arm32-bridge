// Indexes over properties and groups of properties that no two objects may share.
//
// Used by model classes (`#Index`, `#Unique`) and by schema_building.swift.
// Uses model_shapes.swift to turn key paths into property names.
//
// Main parts, in order: what the builder asks for, the index, and the uniqueness constraint.

import Foundation

/// A property group that the builder reads as property names.
protocol PropertyGroups {
    var groupedKeyPaths: [[AnyKeyPath]] { get }
}

protocol IndexGroups: PropertyGroups {
    var kinds: [String] { get }
}

protocol UniqueGroups: PropertyGroups {}

extension Schema {
    final public class Index<T>: SchemaProperty, CustomDebugStringConvertible, Hashable, Codable
    where T: PersistentModel {
        public enum Types<P> where P: PersistentModel {
            case binary([PartialKeyPath<P>])
            case rtree([PartialKeyPath<P>])

            var keyPaths: [PartialKeyPath<P>] {
                switch self {
                case .binary(let paths), .rtree(let paths): return paths
                }
            }
        }

        private var title = ""
        private var formerTitle = ""
        private var type: any Any.Type = T.self

        final public var name: String {
            get { title }
            set { title = newValue }
        }

        final public var originalName: String {
            get { formerTitle }
            set { formerTitle = newValue }
        }

        final public var valueType: any Any.Type {
            get { type }
            set { type = newValue }
        }

        final public var isUnique: Bool { false }

        public static func == (lhs: Schema.Index<T>, rhs: Schema.Index<T>) -> Bool {
            lhs === rhs || lhs.groupedNames == rhs.groupedNames
        }

        final public func hash(into hasher: inout Hasher) {
            hasher.combine(groupedNames)
        }

        final public let indices: [Schema.Index<T>.Types<T>]

        public init(_ indices: Schema.Index<T>.Types<T>...) {
            self.indices = indices
        }

        public init(_ binaryIndices: [PartialKeyPath<T>]...) {
            indices = binaryIndices.map { .binary($0) }
        }

        final public var debugDescription: String { "Index(\(groupedNames))" }

        public enum CodingKeys: CodingKey {
            case indices
        }

        final public func encode(to encoder: any Encoder) throws {
            var values = encoder.container(keyedBy: CodingKeys.self)
            try values.encode(groupedNames, forKey: .indices)
        }

        public init(from decoder: any Decoder) throws {
            let values = try decoder.container(keyedBy: CodingKeys.self)
            let names = try values.decode([[String]].self, forKey: .indices)
            let shape = ModelShape.of(T.self)
            indices = names.map { .binary($0.compactMap { shape.keyPath(named: $0) as? PartialKeyPath<T> }) }
        }

        final public var hashValue: Int {
            var hasher = Hasher()
            hash(into: &hasher)
            return hasher.finalize()
        }

        private var groupedNames: [[String]] {
            let shape = ModelShape.of(T.self)
            return groupedKeyPaths.map { group in group.compactMap { shape.name(of: $0) } }
        }
    }

    final public class Unique<T>: SchemaProperty, CustomDebugStringConvertible, Hashable, Codable
    where T: PersistentModel {
        private var title = ""
        private var formerTitle = ""
        private var type: any Any.Type = T.self

        final public var name: String {
            get { title }
            set { title = newValue }
        }

        final public var originalName: String {
            get { formerTitle }
            set { formerTitle = newValue }
        }

        final public var valueType: any Any.Type {
            get { type }
            set { type = newValue }
        }

        final public var isUnique: Bool { true }

        public static func == (lhs: Schema.Unique<T>, rhs: Schema.Unique<T>) -> Bool {
            lhs === rhs || lhs.groupedNames == rhs.groupedNames
        }

        final public func hash(into hasher: inout Hasher) {
            hasher.combine(groupedNames)
        }

        final public let constraints: [[PartialKeyPath<T>]]

        public init(_ constraints: [PartialKeyPath<T>]...) {
            self.constraints = constraints
        }

        final public var debugDescription: String { "Unique(\(groupedNames))" }

        public enum CodingKeys: CodingKey {
            case constraints
        }

        final public func encode(to encoder: any Encoder) throws {
            var values = encoder.container(keyedBy: CodingKeys.self)
            try values.encode(groupedNames, forKey: .constraints)
        }

        public init(from decoder: any Decoder) throws {
            let values = try decoder.container(keyedBy: CodingKeys.self)
            let names = try values.decode([[String]].self, forKey: .constraints)
            let shape = ModelShape.of(T.self)
            constraints = names.map { $0.compactMap { shape.keyPath(named: $0) as? PartialKeyPath<T> } }
        }

        final public var hashValue: Int {
            var hasher = Hasher()
            hash(into: &hasher)
            return hasher.finalize()
        }

        private var groupedNames: [[String]] {
            let shape = ModelShape.of(T.self)
            return groupedKeyPaths.map { group in group.compactMap { shape.name(of: $0) } }
        }
    }
}

extension Schema.Index: IndexGroups {
    var kinds: [String] {
        indices.map { index in
            if case .rtree = index { return "rtree" }
            return "binary"
        }
    }

    var groupedKeyPaths: [[AnyKeyPath]] { indices.map { $0.keyPaths.map { $0 as AnyKeyPath } } }
}

extension Schema.Unique: UniqueGroups {
    var groupedKeyPaths: [[AnyKeyPath]] { constraints.map { $0.map { $0 as AnyKeyPath } } }
}
