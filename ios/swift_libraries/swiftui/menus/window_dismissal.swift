// Dismisses a window scene through the application that owns it.
//
// Used by the dismissWindow environment action.
// Uses UIKit scene sessions and the window name carried by SwiftUI.
//
// Main parts, in order: the action and its environment value.

import Foundation
import UIKit

@MainActor @preconcurrency
public struct DismissWindowAction {
    nonisolated init() {}

    public func callAsFunction() { close(id: nil, value: nil) }

    public func callAsFunction(id: String) { close(id: id, value: nil) }

    public func callAsFunction<Value: Codable & Hashable>(id: String, value: Value) {
        close(id: id, value: encoded(value))
    }

    public func callAsFunction<Value: Codable & Hashable>(value: Value) {
        close(id: nil, value: encoded(value))
    }

    private func encoded<Value: Codable>(_ value: Value) -> Data? {
        return try? JSONEncoder().encode(value)
    }

    private func close(id: String?, value: Data?) {
        let app = UIApplication.shared
        guard app.supportsMultipleScenes else { return }
        let current = app.connectedScenes.compactMap { $0 as? UIWindowScene }
            .first { $0.windows.contains { $0.isKeyWindow } }?.session
        for session in app.openSessions {
            if let id {
                guard session.configuration.name == id || session.persistentIdentifier == id else { continue }
            } else if value == nil, session !== current {
                continue
            }
            if let value, session.stateRestorationActivity?.userInfo?["windowValue"] as? Data != value { continue }
            app.requestSceneSessionDestruction(session, options: nil, errorHandler: nil)
        }
    }
}

extension EnvironmentValues {
    public var dismissWindow: DismissWindowAction { return DismissWindowAction() }
}
