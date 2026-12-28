// An entity's own card: what the app says one of its entities looks like when the system shows it.
//
// Used by entities that are `SnippetRepresentableEntity`, and by `CardSnippet` in `_AppIntents_SwiftUI`.
// Uses the entities. This phone has no place where the system shows such cards, so the cards are never asked for.
//
// Main parts, in order: what goes in and comes out, the two protocols, and the builder.

public struct _EntitySnippetContent_Input<Entity> where Entity: AppEntity {
    public let _gamebridgeEntity: Entity

    public init(_gamebridgeEntity: Entity) { self._gamebridgeEntity = _gamebridgeEntity }
}

public struct _EntitySnippetContent_Output {
    /// The views of the card, from top to bottom.
    public let _gamebridgeViews: [Any]

    public init(_gamebridgeViews: [Any]) { self._gamebridgeViews = _gamebridgeViews }
}

public protocol EntitySnippetContent<Entity> {
    associatedtype Entity: AppEntity

    @MainActor func _make(input: Self.Input) async throws -> Self.Output

    typealias Input = _EntitySnippetContent_Input<Self.Entity>
    typealias Output = _EntitySnippetContent_Output
}

extension EntitySnippetContent {
    /// The margins are those of the system's card, and no card is shown here.
    public func contentMarginsDisabled(_ disabled: Bool = true) -> some EntitySnippetContent<Self.Entity> { self }
}

public protocol SnippetRepresentableEntity: AppEntity {
    typealias Snippet = EntitySnippetContent<Self>
    associatedtype Body: EntitySnippetContent where Self == Self.Body.Entity

    @EntitySnippetContentBuilder<Self> static var snippet: Self.Body { get }
}

@resultBuilder
public enum EntitySnippetContentBuilder<Entity> where Entity: AppEntity {
    public static func buildExpression(
        _ expression: some EntitySnippetContent<Entity>
    ) -> some EntitySnippetContent<Entity> {
        expression
    }

    public static func buildBlock<C>(_ content: C) -> some EntitySnippetContent<Entity>
    where Entity == C.Entity, C: EntitySnippetContent {
        content
    }

    public static func buildBlock<C1, C2>(_ c1: C1, _ c2: C2) -> some EntitySnippetContent<Entity>
    where Entity == C1.Entity, C1: EntitySnippetContent, C2: EntitySnippetContent, C1.Entity == C2.Entity {
        PairedSnippetContent(first: c1, second: c2)
    }
}

/// Two pieces of a card, one under the other.
struct PairedSnippetContent<First, Second>: EntitySnippetContent
where First: EntitySnippetContent, Second: EntitySnippetContent, First.Entity == Second.Entity {
    typealias Entity = First.Entity

    let first: First
    let second: Second

    @MainActor func _make(input: _EntitySnippetContent_Input<First.Entity>) async throws -> _EntitySnippetContent_Output
    {
        let above = try await first._make(input: input)
        let below = try await second._make(input: input)
        return _EntitySnippetContent_Output(_gamebridgeViews: above._gamebridgeViews + below._gamebridgeViews)
    }
}
