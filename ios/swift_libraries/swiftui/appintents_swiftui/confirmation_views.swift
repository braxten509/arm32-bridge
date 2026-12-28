// Asking the person to confirm or choose with a view, which only the system's own screens can do.
//
// Used by intents that show what they are about to do.
// Uses AppIntents' errors. Nothing on this phone can ask, so each call says the device can't.
//
// Main parts, in order: an intent's questions, then a parameter's.

@_exported import AppIntents
import SwiftUI

extension AppIntent {
    public func requestConfirmation<Content: View>(
        conditions: ConfirmationConditions = [], actionName: ConfirmationActionName = .`continue`,
        dialog: IntentDialog? = nil, showDialogAsPrompt: Bool = true, @ViewBuilder content: () -> Content
    ) async throws {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    public func requestChoice<Content: View>(
        between options: [IntentChoiceOption], dialog: IntentDialog? = nil, @ViewBuilder content: () -> Content
    ) async throws -> IntentChoiceOption {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    public func requestChoice<Content: View>(
        between options: [IntentChoiceOption], dialog: IntentDialog? = nil, view: Content
    ) async throws -> IntentChoiceOption {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }
}

extension IntentParameter {
    final public func requestConfirmation<ViewType: View>(
        for itemToConfirm: Value.ValueType, dialog: IntentDialog? = nil, @ViewBuilder view: () -> ViewType
    ) async throws -> Bool {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    final public func requestConfirmation<ViewType: View>(
        for itemToConfirm: Value.ValueType, dialog: IntentDialog? = nil, view: ViewType
    ) async throws -> Bool {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }
}

extension IntentParameterContext {
    public func requestConfirmation<ViewType: View>(
        for itemToConfirm: Value.ValueType, dialog: IntentDialog? = nil, @ViewBuilder view: () -> ViewType
    ) async throws -> Bool {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    public func requestConfirmation<ViewType: View>(
        for itemToConfirm: Value.ValueType, dialog: IntentDialog? = nil, view: ViewType
    ) async throws -> Bool {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }
}
