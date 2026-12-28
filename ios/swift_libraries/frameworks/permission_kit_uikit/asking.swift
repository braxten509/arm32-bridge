// Asking a permission question over a UIKit screen, which ends at once without Family Sharing.
//
// Used by UIKit apps.
// Uses PermissionKit.
//
// Main parts, in order: the centre's calls, then the older limits' call.

@_exported import PermissionKit
import PermissionKit
import UIKit

extension AskCenter {
    public func ask(
        _ question: PermissionQuestion<CommunicationTopic>, in viewController: UIViewController
    ) async throws {
        throw AskError.communicationLimitsNotEnabled
    }

    public func ask(
        _ question: PermissionQuestion<SignificantAppUpdateTopic>, in viewController: UIViewController
    ) async throws {
        throw AskError.notAvailable
    }

    @MainActor public func askSignificantChangePermission(
        for question: PermissionQuestion<SignificantAppUpdateTopic>, permissionFlow: PermissionFlow,
        in viewController: UIViewController
    ) async throws -> PermissionResult {
        throw AskError.notAvailable
    }
}

extension CommunicationLimits {
    public func ask(
        _ question: PermissionQuestion<CommunicationTopic>, in viewController: UIViewController
    ) async throws {
        throw AskError.communicationLimitsNotEnabled
    }
}
