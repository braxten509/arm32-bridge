// The card an app draws for one of its entities, in the sizes the system would ask for.
//
// Used by entities that are `SnippetRepresentableEntity`.
// Uses AppIntents' snippet content. This phone has no place where the system shows such cards.
//
// Main parts, in order: the card, its sizes and what it is told, then the margins and background it may name.

@_exported import AppIntents
import SwiftUI

public struct CardSnippet<Entity, Content>: EntitySnippetContent, Sendable where Entity: AppEntity, Content: View {
    private let families: [CardSnippetFamily]
    private let content: @MainActor @Sendable (Entity, CardSnippetContext) -> Content

    public init(
        supportedFamilies: [CardSnippetFamily],
        @ViewBuilder content: @escaping @MainActor @Sendable (Entity, CardSnippetContext) -> Content
    ) {
        families = supportedFamilies
        self.content = content
    }

    @MainActor public func _make(
        input: CardSnippet<Entity, Content>.Input
    ) async throws -> CardSnippet<Entity, Content>.Output {
        let context = CardSnippetContext(family: families.first ?? .standard)
        return _EntitySnippetContent_Output(_gamebridgeViews: [content(input._gamebridgeEntity, context)])
    }
}

public struct CardSnippetFamily: Hashable, Sendable {
    private let size: Int

    public static var compact: CardSnippetFamily { CardSnippetFamily(size: 0) }
    public static var standard: CardSnippetFamily { CardSnippetFamily(size: 1) }

    public static func == (a: CardSnippetFamily, b: CardSnippetFamily) -> Bool { a.size == b.size }

    public func hash(into hasher: inout Hasher) { hasher.combine(size) }
}

public struct CardSnippetContext: Sendable, Equatable {
    public let family: CardSnippetFamily

    public static func == (a: CardSnippetContext, b: CardSnippetContext) -> Bool { a.family == b.family }
}

private struct SnippetContentMarginsKey: EnvironmentKey {
    static var defaultValue: EdgeInsets { EdgeInsets() }
}

extension EnvironmentValues {
    /// The room the system's card leaves around its content; there is no such card here.
    public var snippetContentMargins: EdgeInsets { self[SnippetContentMarginsKey.self] }
}

extension ContainerBackgroundPlacement {
    public static let cardSnippet: ContainerBackgroundPlacement = ._gamebridgeCardSnippet
}
