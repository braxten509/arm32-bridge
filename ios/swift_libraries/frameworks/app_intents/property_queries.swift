// Queries that the system's "Find" action filters and sorts by an entity's properties.
//
// Used by apps that declare what can be searched and sorted; only Shortcuts would ask, and this phone has none.
// Uses the entities, their properties and `property_comparators.swift`.
//
// Main parts, in order: the query, the list of searchable properties, and the ways of sorting.

import Foundation

public protocol EntityPropertyQuery: EntityQuery {
    associatedtype ComparatorMappingType

    static var properties: QueryProperties { get }
    static var sortingOptions: SortingOptions { get }
    static var findIntentDescription: IntentDescription? { get }

    func entities(
        matching comparators: [ComparatorMappingType], mode: ComparatorMode, sortedBy: [EntityQuerySort<Entity>],
        limit: Int?
    ) async throws -> Result
}

extension EntityPropertyQuery {
    public typealias ComparatorMode = EntityQueryComparatorMode
    public typealias QueryProperties = EntityQueryProperties<Entity, ComparatorMappingType>
    public typealias Property = EntityQueryProperty
    public typealias SortingOptions = EntityQuerySortingOptions<Entity>
    public typealias SortableBy = EntityQuerySortableByProperty<Entity>
    public typealias Sort = EntityQuerySort

    public static var findIntentDescription: IntentDescription? { nil }
}

@frozen public enum EntityQueryComparatorMode {
    case and
    case or
}

public class EntityQueryPropertyDeclaration<Entity, ComparatorMappingType> {
    let path: AnyKeyPath

    init(path: AnyKeyPath) { self.path = path }
}

final public class EntityQueryProperty<Entity, Subject, Property, PropertyType, ComparatorMappingType>:
    EntityQueryPropertyDeclaration<Entity, ComparatorMappingType>
where
    Entity: AppEntity, Subject: AppEntity, Property: EntityProperty<PropertyType>, PropertyType: _IntentValue,
    PropertyType: Sendable
{
    public typealias QueryComparators = [AnyEntityQueryComparator<
        Entity, Subject, Property, PropertyType, ComparatorMappingType
    >]

    let comparators: QueryComparators

    public init(
        _ keyPath: KeyPath<Subject, Property>, entityProvider: @escaping (Entity) -> Subject,
        @EntityQueryComparatorsBuilder<Entity, Subject, Property, PropertyType, ComparatorMappingType>
        comparators: () -> EntityQueryProperty<
            Entity, Subject, Property, PropertyType, ComparatorMappingType
        >.QueryComparators
    ) {
        self.comparators = comparators()
        super.init(path: keyPath)
    }

    public convenience init(
        _ keyPath: KeyPath<Subject, Property>,
        @EntityQueryComparatorsBuilder<Entity, Entity, Property, PropertyType, ComparatorMappingType>
        comparators: () -> EntityQueryProperty<
            Entity, Subject, Property, PropertyType, ComparatorMappingType
        >.QueryComparators
    ) where Entity == Subject {
        self.init(keyPath, entityProvider: { $0 }, comparators: comparators)
    }
}

public struct EntityQueryProperties<Entity, ComparatorMappingType> where Entity: AppEntity {
    let list: [EntityQueryPropertyDeclaration<Entity, ComparatorMappingType>]

    public init(
        @EntityQueryPropertiesBuilder<Entity, ComparatorMappingType>
        properties: () -> [EntityQueryPropertyDeclaration<Entity, ComparatorMappingType>]
    ) {
        list = properties()
    }

    public subscript(index: Int) -> EntityQueryPropertyDeclaration<Entity, ComparatorMappingType> { list[index] }
}

@resultBuilder
public enum EntityQueryPropertiesBuilder<Entity, ComparatorMappingType> where Entity: AppEntity {
    public static func buildExpression(
        _ expression: EntityQueryPropertyDeclaration<Entity, ComparatorMappingType>
    ) -> EntityQueryPropertyDeclaration<Entity, ComparatorMappingType> {
        expression
    }

    public static func buildBlock(
        _ components: EntityQueryPropertyDeclaration<Entity, ComparatorMappingType>...
    ) -> [EntityQueryPropertyDeclaration<Entity, ComparatorMappingType>] {
        components
    }
}

public struct EntityQuerySort<Entity> where Entity: AppEntity {
    @frozen public enum Ordering {
        case ascending
        case descending
    }

    public let by: PartialKeyPath<Entity>
    public let order: EntityQuerySort<Entity>.Ordering
}

public struct EntityQuerySortableByProperty<Entity> where Entity: AppEntity {
    let path: PartialKeyPath<Entity>

    public init<Property: AnyIntentValue>(_ keyPath: KeyPath<Entity, Property>) { path = keyPath }
}

public struct EntityQuerySortingOptions<Entity> where Entity: AppEntity {
    let list: [EntityQuerySortableByProperty<Entity>]

    public init() { list = [] }

    public init(
        @EntityQuerySortingOptionsBuilder<Entity> content: () -> [EntityQuerySortableByProperty<Entity>]
    ) {
        list = content()
    }

    public subscript(index: Int) -> EntityQuerySortableByProperty<Entity> { list[index] }
}

@resultBuilder
public enum EntityQuerySortingOptionsBuilder<Entity> where Entity: AppEntity {
    public static func buildExpression(
        _ expression: EntityQuerySortableByProperty<Entity>
    ) -> EntityQuerySortableByProperty<Entity> {
        expression
    }

    public static func buildBlock(
        _ components: EntityQuerySortableByProperty<Entity>...
    ) -> [EntityQuerySortableByProperty<Entity>] {
        components
    }
}
