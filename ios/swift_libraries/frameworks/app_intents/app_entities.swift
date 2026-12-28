// The app's own things that intents can name: fixed cases, entities with ids, and the queries that find them.
//
// Used by parameters, widget configurations and shortcuts.
// Uses the value protocol and the display representations.
//
// Main parts, in order: fixed cases, entities and their ids, the queries, and lists offered to choose from.

import Foundation

public protocol AppEnum: AppValue, StaticDisplayRepresentable, RawRepresentable
where RawValue: LosslessStringConvertible {}

extension AppEnum {
    public static var defaultResolverSpecification: some ResolverSpecification { EmptyResolverSpecification<Self>() }
}

public protocol _SystemIntentValue: DisplayRepresentable, PersistentlyIdentifiable, _IntentValue, Sendable {}

public protocol AppEntity: AppValue, DisplayRepresentable, Identifiable
where Self == ValueType, ID: EntityIdentifierConvertible, ID: Sendable {
    associatedtype DefaultQuery: EntityQuery where ValueType == DefaultQuery.Entity

    static var defaultQuery: DefaultQuery { get }
    static var authenticationPolicy: IntentAuthenticationPolicy { get }
}

extension AppEntity {
    public static var authenticationPolicy: IntentAuthenticationPolicy { .alwaysAllowed }

    public static var defaultResolverSpecification: EmptyResolverSpecification<Self> { EmptyResolverSpecification() }
}

extension AppEntity where Self: CaseDisplayRepresentable {
    public var displayRepresentation: DisplayRepresentation {
        Self.caseDisplayRepresentations[self] ?? DisplayRepresentation(stringLiteral: "\(self)")
    }
}

extension AppEntity where Self: RawRepresentable, ID == RawValue {
    public static var defaultQuery: _RawRepresentableStringQuery<Self> { _RawRepresentableStringQuery() }

    public var id: ID { rawValue }
}

public protocol TransientAppEntity: AppEntity {
    init()
}

public struct EntityIdentifier: CustomStringConvertible, Hashable, Sendable {
    public let entityType: any AppEntity.Type
    public let identifier: String

    /// Nothing here limits how long an id is; this is a length no app's id comes near.
    public static let valueMaximumLength: Int = 4096

    public init<Entity: AppEntity>(for entity: Entity) {
        self.init(type: Entity.self, identifier: entity.id.entityIdentifierString)
    }

    public init<Entity: AppEntity>(for entityType: Entity.Type, identifier: Entity.ID) {
        self.init(type: entityType, identifier: identifier.entityIdentifierString)
    }

    /// Reads back what `description` wrote, for a type that was named since the app started.
    public init?(activityIdentifier: String) {
        guard let slash = activityIdentifier.firstIndex(of: "/"),
            let known = namedEntityTypes.type(of: String(activityIdentifier[..<slash]))
        else { return nil }
        self.init(type: known, identifier: String(activityIdentifier[activityIdentifier.index(after: slash)...]))
    }

    private init(type: any AppEntity.Type, identifier: String) {
        entityType = type
        self.identifier = identifier
        namedEntityTypes.keep(type, as: type.persistentIdentifier)
    }

    public var description: String { "\(entityType.persistentIdentifier)/\(identifier)" }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(ObjectIdentifier(entityType))
        hasher.combine(identifier)
    }

    public static func == (lhs: EntityIdentifier, rhs: EntityIdentifier) -> Bool {
        lhs.entityType == rhs.entityType && lhs.identifier == rhs.identifier
    }
}

extension EntityIdentifier: _IntentValue {
    public typealias ValueType = EntityIdentifier
    public typealias UnwrappedType = EntityIdentifier
    public typealias Specification = EmptyResolverSpecification<EntityIdentifier>

    public static var defaultResolverSpecification = EmptyResolverSpecification<EntityIdentifier>()
}

/// The entity types named by ids so far, under their saved names.
private final class NamedEntityTypes: @unchecked Sendable {
    private let lock = NSLock()
    private var types: [String: any AppEntity.Type] = [:]

    func keep(_ type: any AppEntity.Type, as name: String) {
        lock.lock()
        defer { lock.unlock() }
        types[name] = type
    }

    func type(of name: String) -> (any AppEntity.Type)? {
        lock.lock()
        defer { lock.unlock() }
        return types[name]
    }
}

private let namedEntityTypes = NamedEntityTypes()

extension AppEntity where Self: AppEnum {
    public static var defaultResolverSpecification: some ResolverSpecification { EmptyResolverSpecification<Self>() }
}

public protocol ResultsCollection<Result> {
    associatedtype Result: _IntentValue

    var promptLabel: LocalizedStringResource? { get }
    var usesIndexedCollation: Bool { get }
    var items: [Result.ValueType] { get }
    static var empty: Self { get }
}

extension Array: ResultsCollection where Element: _IntentValue {
    public typealias Result = Element

    public var promptLabel: LocalizedStringResource? { nil }
    public var usesIndexedCollation: Bool { false }
    public var items: [Element.ValueType] { compactMap { $0 as? Element.ValueType } }
    public static var empty: [Element] { [] }
}

public protocol DynamicOptionsProvider: _SupportsAppDependencies {
    associatedtype Result: ResultsCollection
    associatedtype DefaultValue: _IntentValue = Result.Result where DefaultValue.ValueType == Result.Result.ValueType

    func results() async throws -> Result
    func defaultResult() async -> DefaultValue?
}

extension DynamicOptionsProvider {
    public typealias ItemCollection = IntentItemCollection
    public typealias ItemSection<R> = IntentItemSection<R> where R == Result.Result
    public typealias Item<R> = IntentItem<R> where R == Result.Result

    public func defaultResult() async -> DefaultValue? { nil }
}

public protocol EntityQuery: DynamicOptionsProvider, PersistentlyIdentifiable, Sendable {
    associatedtype Entity: AppEntity = Result.Result.ValueType where Entity == Result.Result
    associatedtype Result = [Entity]
    typealias ExecutionTargets = IntentExecutionTargets

    static var allowedExecutionTargets: IntentExecutionTargets { get }

    init()

    func entities(for identifiers: [Entity.ID]) async throws -> [Entity]
    func suggestedEntities() async throws -> Result
    func displayRepresentations(for identifiers: [Entity.ID]) async throws -> [Entity.ID: DisplayRepresentation]
}

extension EntityQuery {
    public func suggestedEntities() async throws -> Result { Result.empty }

    public func results() async throws -> Result { try await suggestedEntities() }

    public static var allowedExecutionTargets: IntentExecutionTargets { .default }

    public func displayRepresentations(
        for identifiers: [Entity.ID]
    ) async throws -> [Entity.ID: DisplayRepresentation] {
        let found = try await entities(for: identifiers)
        return Dictionary(found.map { ($0.id, $0.displayRepresentation) }, uniquingKeysWith: { first, _ in first })
    }
}

public protocol EntityStringQuery: EntityQuery {
    func entities(matching string: String) async throws -> Result
}

public protocol EnumerableEntityQuery: EntityQuery {
    func allEntities() async throws -> Result
    static var findIntentDescription: IntentDescription? { get }
}

extension EnumerableEntityQuery {
    public static var findIntentDescription: IntentDescription? { nil }

    public func suggestedEntities() async throws -> Result { try await allEntities() }
}

public struct _RawRepresentableStringQuery<Entity>: EntityStringQuery
where Entity: AppEntity, Entity: RawRepresentable, Entity.ID == Entity.RawValue {
    public typealias DefaultValue = [Entity]
    public typealias Result = [Entity]

    public init() {}

    public func entities(for identifiers: [Entity.ID]) async throws -> [Entity] {
        identifiers.compactMap { Entity(rawValue: $0) }
    }

    public func entities(matching string: String) async throws -> [Entity] {
        guard let identifier = Entity.ID.entityIdentifier(for: string), let entity = Entity(rawValue: identifier)
        else { return [] }
        return [entity]
    }
}

extension _RawRepresentableStringQuery where Entity: CaseIterable {
    public func suggestedEntities() async throws -> [Entity] { Array(Entity.allCases) }

    public func entities(matching string: String) async throws -> [Entity] {
        Entity.allCases.filter {
            String(localized: $0.displayRepresentation.title).localizedCaseInsensitiveContains(string)
        }
    }
}

public struct IntentItem<Value> where Value: _IntentValue {
    public var value: Value
    public var description: DisplayRepresentation

    public init(
        _ value: Value, title: LocalizedStringResource, subtitle: LocalizedStringResource? = nil,
        image: DisplayRepresentation.Image? = nil
    ) {
        self.value = value
        description = DisplayRepresentation(title: title, subtitle: subtitle, image: image)
    }

    public init(_ value: Value) {
        self.value = value
        let shown = (value as? any InstanceDisplayRepresentable)?.displayRepresentation
        description = shown ?? DisplayRepresentation(stringLiteral: "\(value)")
    }
}

extension IntentItem: Sendable where Value: Sendable {}

extension IntentItem {
    @resultBuilder
    public enum Builder {
        public static func buildExpression(_ expression: Value) -> IntentItem<Value> { IntentItem(expression) }

        public static func buildExpression<ExpressionValue: _IntentValue>(
            _ expression: IntentItem<ExpressionValue>
        ) -> IntentItem<ExpressionValue> {
            expression
        }

        public static func buildBlock(_ items: IntentItem<Value>...) -> [IntentItem<Value>] { items }

        public static func buildBlock(_ items: [IntentItem<Value>]) -> [IntentItem<Value>] { items }

        public static func buildArray(_ components: [[IntentItem<Value>]]) -> [IntentItem<Value>] {
            components.flatMap { $0 }
        }

        public static func buildBlock() -> [Value] { [] }
    }
}

public struct IntentItemSection<Result> where Result: _IntentValue {
    public var description: DisplayRepresentation?
    public var items: [IntentItem<Result>]

    public init(items: [IntentItem<Result>]) { self.items = items }

    public init(title: LocalizedStringResource, items: [IntentItem<Result>]) {
        description = DisplayRepresentation(title: title)
        self.items = items
    }

    public init(_ title: LocalizedStringResource, items: [IntentItem<Result>]) {
        self.init(title: title, items: items)
    }

    public init(_ title: LocalizedStringResource, items: [Result]) {
        self.init(title: title, items: items.map { IntentItem($0) })
    }

    public init(
        _ title: LocalizedStringResource? = nil, @IntentItem<Result>.Builder itemsBuilder: () -> [IntentItem<Result>]
    ) {
        description = title.map { DisplayRepresentation(title: $0) }
        items = itemsBuilder()
    }

    public init(
        _ title: LocalizedStringResource, subtitle: LocalizedStringResource? = nil,
        image: DisplayRepresentation.Image? = nil,
        @IntentItem<Result>.Builder itemsBuilder: () -> [IntentItem<Result>]
    ) {
        description = DisplayRepresentation(title: title, subtitle: subtitle, image: image)
        items = itemsBuilder()
    }
}

extension IntentItemSection: Sendable where Result: Sendable {}

extension IntentItemSection {
    @resultBuilder
    public enum Builder {
        public static func buildBlock() -> [IntentItemSection<Result>] { [] }

        public static func buildBlock(_ sections: IntentItemSection<Result>...) -> [IntentItemSection<Result>] {
            sections
        }

        public static func buildBlock(_ items: IntentItem<Result>...) -> [IntentItemSection<Result>] {
            [IntentItemSection(items: items)]
        }
    }
}

public struct IntentItemCollection<Result>: ResultsCollection where Result: _IntentValue {
    public var sections: [IntentItemSection<Result>]
    public var promptLabel: LocalizedStringResource?
    public var usesIndexedCollation: Bool

    public init(
        promptLabel: LocalizedStringResource? = nil, usesIndexedCollation: Bool = false,
        @IntentItemSection<Result>.Builder sectionsBuilder: () -> [IntentItemSection<Result>]
    ) {
        self.init(promptLabel: promptLabel, usesIndexedCollation: usesIndexedCollation, sections: sectionsBuilder())
    }

    public init(
        promptLabel: LocalizedStringResource? = nil, usesIndexedCollation: Bool = false, items: [Result]
    ) where Result: DisplayRepresentable {
        self.init(
            promptLabel: promptLabel, usesIndexedCollation: usesIndexedCollation,
            sections: [IntentItemSection(items: items.map { IntentItem($0) })])
    }

    public init(
        promptLabel: LocalizedStringResource? = nil, usesIndexedCollation: Bool = false,
        sections: [IntentItemSection<Result>]
    ) {
        self.sections = sections
        self.promptLabel = promptLabel
        self.usesIndexedCollation = usesIndexedCollation
    }

    public var items: [Result.ValueType] {
        sections.flatMap { $0.items }.compactMap { $0.value as? Result.ValueType }
    }

    public static var empty: IntentItemCollection<Result> { IntentItemCollection(sections: []) }
}

extension IntentItemCollection: Sendable where Result: Sendable {}
