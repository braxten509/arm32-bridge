// Saying which entity a SwiftUI view shows.
//
// Used by apps that tell Siri what is on the screen.
// Uses AppIntents' entity identifiers. Nothing on this phone asks, so the views stay as they are.
//
// Main parts, in order: one view's entity, a list's selection, then drawn elements.

@_exported import AppIntents
import SwiftUI

extension View {
    nonisolated public func appEntityIdentifier(_ identifier: EntityIdentifier?) -> some View { self }

    nonisolated public func appEntityIdentifier<I: Hashable>(
        forSelectionType itemType: I.Type = I.self, identifier: @escaping @Sendable (I) -> EntityIdentifier?
    ) -> some View {
        self
    }

    nonisolated public func appEntityUIElements(
        _ provider: @escaping @MainActor (AppEntityUIElementsContext) -> [AppEntityUIElement]
    ) -> some View {
        self
    }
}
