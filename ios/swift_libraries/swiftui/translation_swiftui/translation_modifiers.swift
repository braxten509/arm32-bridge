// SwiftUI's translation sheet and task; with no language installed, the sheet closes and the task's calls fail.
//
// Used by SwiftUI apps that translate.
// Uses Translation's session and SwiftUI's `task`.
//
// Main parts, in order: the sheet, then the two tasks.

@_exported import Translation
import Translation
import Foundation
import SwiftUI

/// Carries the app's closure to its task.
private struct Carried<Value>: @unchecked Sendable {
    let value: Value
}

extension View {
    // There is no translation sheet on this phone: it is closed again as soon as it is asked for.
    nonisolated public func translationPresentation(
        isPresented: Binding<Bool>, text: String, attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds),
        arrowEdge: Edge = .top, replacementAction: ((String) -> Void)? = nil
    ) -> some View {
        let shown = Carried(value: isPresented)
        return task(id: isPresented.wrappedValue) {
            await MainActor.run {
                if shown.value.wrappedValue { shown.value.wrappedValue = false }
            }
        }
    }

    nonisolated public func translationTask(
        _ configuration: TranslationSession.Configuration?,
        action: @escaping (_ session: TranslationSession) async -> Void
    ) -> some View {
        let carried = Carried(value: (configuration, action))
        return task(id: configuration) {
            guard let configuration = carried.value.0 else { return }
            await carried.value.1(TranslationSession._gamebridgeSession(configuration))
        }
    }

    nonisolated public func translationTask(
        source: Locale.Language? = nil, target: Locale.Language? = nil,
        action: @escaping (_ session: TranslationSession) async -> Void
    ) -> some View {
        translationTask(TranslationSession.Configuration(source: source, target: target), action: action)
    }

    nonisolated public func translationTask(
        source: Locale.Language? = nil, target: Locale.Language? = nil,
        preferredStrategy: TranslationSession.Strategy,
        action: @escaping (_ session: TranslationSession) async -> Void
    ) -> some View {
        translationTask(
            TranslationSession.Configuration(source: source, target: target, preferredStrategy: preferredStrategy),
            action: action)
    }
}
