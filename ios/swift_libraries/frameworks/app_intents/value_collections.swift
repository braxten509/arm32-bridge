// Many entities as one value, and searches inside the app as values.
//
// Used by intents that act on a selection of entities, and by the intents that show search results.
// Uses the entities and the value protocol.
//
// Main parts, in order: what counts as a list, the collection of entities, and the two searches.

import Foundation

public protocol _SequenceIntentValue: _IntentValue {
    associatedtype UnderlyingSequence: Collection
    var sequence: UnderlyingSequence { get }
}

extension _SequenceIntentValue where Self: Collection {
    public var sequence: Self { self }
}

extension Array: _SequenceIntentValue where Element: _IntentValue {
    public typealias UnderlyingSequence = [Element]
}

extension Set: _SequenceIntentValue where Element: _IntentValue {
    public typealias UnderlyingSequence = Set<Element>
}

public protocol AppEntityCollectionValue: _IntentValue {}

extension Array: AppEntityCollectionValue where Element: AppEntity {}
extension Set: AppEntityCollectionValue where Element: AppEntity {}
extension EntityCollection: AppEntityCollectionValue {}

/// Entities held by their ids, fetched only when asked for.
public struct EntityCollection<Entity>: Equatable, Sendable where Entity: AppEntity {
    public var identifiers: [Entity.ID]

    public init(identifiers: [Entity.ID] = []) { self.identifiers = identifiers }

    public init(entities: [Entity]) { identifiers = entities.map(\.id) }

    public var count: Int { identifiers.count }

    public var isEmpty: Bool { identifiers.isEmpty }

    public static func == (a: EntityCollection<Entity>, b: EntityCollection<Entity>) -> Bool {
        a.identifiers == b.identifiers
    }
}

extension EntityCollection {
    public func resolvedEntities() async throws -> [Entity] {
        try await Entity.defaultQuery.entities(for: identifiers)
    }

    public mutating func append(_ identifier: Entity.ID) { identifiers.append(identifier) }

    public mutating func append(_ entity: Entity) { identifiers.append(entity.id) }

    public mutating func append(contentsOf newIdentifiers: [Entity.ID]) {
        identifiers.append(contentsOf: newIdentifiers)
    }

    public mutating func append(contentsOf entities: [Entity]) { identifiers.append(contentsOf: entities.map(\.id)) }

    public mutating func remove(_ identifier: Entity.ID) { identifiers.removeAll { $0 == identifier } }

    public mutating func remove(_ entity: Entity) { remove(entity.id) }

    public func contains(_ identifier: Entity.ID) -> Bool { identifiers.contains(identifier) }

    public func contains(_ entity: Entity) -> Bool { identifiers.contains(entity.id) }
}

extension EntityCollection: Collection {
    public var startIndex: Int { identifiers.startIndex }
    public var endIndex: Int { identifiers.endIndex }

    public subscript(position: Int) -> Entity.ID { identifiers[position] }

    public func index(after i: Int) -> Int { identifiers.index(after: i) }
}

extension EntityCollection: ExpressibleByArrayLiteral {
    public init(arrayLiteral elements: Entity.ID...) { self.init(identifiers: elements) }
}

extension EntityCollection: _IntentValue {
    public typealias ValueType = Entity
    public typealias UnwrappedType = EntityCollection<Entity>

    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<EntityCollection<Entity>>()
    }
}

public protocol SearchCriteria: _IntentValue, Hashable, Sendable {
    associatedtype SearchScopes = Void
}

public struct EntityCollectionSearchCriteria<Entity>: SearchCriteria, Sendable where Entity: AppEntity {
    public typealias SearchScopes = Void
    public typealias ValueType = EntityCollectionSearchCriteria<Entity>
    public typealias UnwrappedType = EntityCollectionSearchCriteria<Entity>

    public var entities: EntityCollection<Entity>

    public init(entities: EntityCollection<Entity>) { self.entities = entities }

    public static func == (a: Self, b: Self) -> Bool { a.entities == b.entities }

    public func hash(into hasher: inout Hasher) {
        for identifier in entities { hasher.combine(identifier) }
    }

    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<EntityCollectionSearchCriteria<Entity>>()
    }
}

public struct StringSearchCriteria: SearchCriteria, Sendable {
    public typealias SearchScopes = [StringSearchScope]
    public typealias ValueType = StringSearchCriteria
    public typealias UnwrappedType = StringSearchCriteria

    public var term: String

    public init(term: String) { self.term = term }
}

extension StringSearchCriteria {
    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<StringSearchCriteria>()
    }
}

public struct StringSearchCriteriaFromStringResolverSpecificification: Resolver {
    public typealias Input = String
    public typealias Output = StringSearchCriteria

    public func resolve(
        from input: String, context: IntentParameterContext<StringSearchCriteria>
    ) async throws -> StringSearchCriteria? {
        StringSearchCriteria(term: input)
    }
}

public enum StringSearchScope: String, AppEnum {
    case general
    case movies
    case tv
    case freeformVideo

    public static var typeDisplayRepresentation: TypeDisplayRepresentation = "Search Scope"

    public static var caseDisplayRepresentations: [StringSearchScope: DisplayRepresentation] = [
        .general: "General", .movies: "Movies", .tv: "TV", .freeformVideo: "Videos",
    ]
}

public enum VideoCategory: String, AppEnum {
    case movies
    case tv
    case freeform

    public static var typeDisplayRepresentation: TypeDisplayRepresentation = "Video Category"

    public static var caseDisplayRepresentations: [VideoCategory: DisplayRepresentation] = [
        .movies: "Movies", .tv: "TV", .freeform: "Videos",
    ]
}
