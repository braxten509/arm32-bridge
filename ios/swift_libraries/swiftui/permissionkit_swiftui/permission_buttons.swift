// SwiftUI's buttons and action for permission questions, which can't be sent without Family Sharing.
//
// Used by SwiftUI apps with chat or friends.
// Uses PermissionKit and SwiftUI's button.
//
// Main parts, in order: the environment's action, and the two buttons.

@_exported import PermissionKit
import PermissionKit
import SwiftUI

public struct AskPermissionAction {
    @MainActor public func callAsFunction<Topic: QuestionTopic>(_ question: PermissionQuestion<Topic>) async throws {
        if Topic.self == CommunicationTopic.self { throw AskError.communicationLimitsNotEnabled }
        throw AskError.notAvailable
    }
}

extension EnvironmentValues {
    public var askPermission: AskPermissionAction { AskPermissionAction() }
}

@MainActor @preconcurrency public struct CommunicationLimitsButton<Label>: View where Label: View {
    public let question: PermissionQuestion<CommunicationTopic>
    private let label: () -> Label

    public init(question: PermissionQuestion<CommunicationTopic>, @ViewBuilder label: @escaping () -> Label) {
        self.question = question
        self.label = label
    }

    public var body: some View {
        Button(action: {}, label: label)
    }
}

@MainActor @preconcurrency
public struct PermissionButton<Topic, Label>: View where Topic: QuestionTopic, Label: View {
    public let question: PermissionQuestion<Topic>
    private let label: () -> Label
    private let pressed: () -> Void

    public init(question: PermissionQuestion<Topic>, @ViewBuilder label: @escaping () -> Label)
    where Topic == CommunicationTopic {
        self.question = question
        self.label = label
        pressed = {}
    }

    public init(question: PermissionQuestion<Topic>, @ViewBuilder label: @escaping () -> Label)
    where Topic == SignificantAppUpdateTopic {
        self.question = question
        self.label = label
        pressed = {}
    }

    public init(
        question: PermissionQuestion<Topic>, permissionFlow: PermissionFlow,
        onPermissionResult: @escaping (Result<PermissionResult, any Error>) -> Void,
        @ViewBuilder label: @escaping () -> Label
    ) where Topic == SignificantAppUpdateTopic {
        self.question = question
        self.label = label
        pressed = { onPermissionResult(.failure(AskError.notAvailable)) }
    }

    public var body: some View {
        Button(action: pressed, label: label)
    }
}

extension CommunicationLimitsButton: Sendable {}
extension PermissionButton: Sendable {}
