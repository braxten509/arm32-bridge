// Converts UIKit notices into typed Foundation messages.
//
// Used by callers that observe focus changes.
// Uses NotificationCenter and the original notification payloads.
//
// Main parts, in order: messages and their observation names.

import Foundation

extension UIFocusSystem {
    public struct DidUpdateMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIFocusSystem
        public static var name: Notification.Name { Notification.Name("UIFocusDidUpdateNotification") }
        public var updateContext: UIFocusUpdateContext?
        public var animationCoordinator: UIFocusAnimationCoordinator?
        public var focusSystem: UIFocusSystem

        public init(
            updateContext: UIFocusUpdateContext?,
            animationCoordinator: UIFocusAnimationCoordinator?,
            focusSystem: UIFocusSystem
        ) {
            self.updateContext = updateContext
            self.animationCoordinator = animationCoordinator
            self.focusSystem = focusSystem
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            let updateContext = notification.userInfo?["UIFocusUpdateContextKey"] as? UIFocusUpdateContext
            let animationCoordinator = notification.userInfo?[
                "UIFocusUpdateAnimationCoordinatorKey"
            ] as? UIFocusAnimationCoordinator
            guard let focusSystem = notification.object as? UIFocusSystem else { return nil }
            return Self(
                updateContext: updateContext,
                animationCoordinator: animationCoordinator,
                focusSystem: focusSystem
            )
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            var info: [AnyHashable: Any] = [:]
            if let updateContext = message.updateContext { info["UIFocusUpdateContextKey"] = updateContext }
            if let animationCoordinator = message.animationCoordinator {
                info["UIFocusUpdateAnimationCoordinatorKey"] = animationCoordinator
            }
            return Notification(name: name, object: message.focusSystem, userInfo: info)
        }
    }

    public struct MovementDidFailMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIFocusSystem
        public static var name: Notification.Name { Notification.Name("UIFocusMovementDidFailNotification") }
        public var updateContext: UIFocusUpdateContext?
        public var focusSystem: UIFocusSystem

        public init(updateContext: UIFocusUpdateContext?, focusSystem: UIFocusSystem) {
            self.updateContext = updateContext
            self.focusSystem = focusSystem
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            let updateContext = notification.userInfo?["UIFocusUpdateContextKey"] as? UIFocusUpdateContext
            guard let focusSystem = notification.object as? UIFocusSystem else { return nil }
            return Self(updateContext: updateContext, focusSystem: focusSystem)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            var info: [AnyHashable: Any] = [:]
            if let updateContext = message.updateContext { info["UIFocusUpdateContextKey"] = updateContext }
            return Notification(name: name, object: message.focusSystem, userInfo: info)
        }
    }
}

extension UIViewController {
    public struct ShowDetailTargetDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIViewController
        public static var name: Notification.Name {
            Notification.Name("UIViewControllerShowDetailTargetDidChangeNotification")
        }
        public var viewController: UIViewController

        public init(viewController: UIViewController) {
            self.viewController = viewController
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let viewController = notification.object as? UIViewController else { return nil }
            return Self(viewController: viewController)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.viewController)
        }
    }
}

extension UITableView {
    public struct SelectionDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UITableView
        public static var name: Notification.Name { Notification.Name("UITableViewSelectionDidChangeNotification") }
        public var tableView: UITableView

        public init(tableView: UITableView) {
            self.tableView = tableView
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let tableView = notification.object as? UITableView else { return nil }
            return Self(tableView: tableView)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.tableView)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIViewController.ShowDetailTargetDidChangeMessage> {
    @_alwaysEmitIntoClient public static var showDetailTargetDidChange:
        NotificationCenter.BaseMessageIdentifier<UIViewController.ShowDetailTargetDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIFocusSystem.DidUpdateMessage> {
    @_alwaysEmitIntoClient public static var didUpdate:
        NotificationCenter.BaseMessageIdentifier<UIFocusSystem.DidUpdateMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIFocusSystem.MovementDidFailMessage> {
    @_alwaysEmitIntoClient public static var movementDidFail:
        NotificationCenter.BaseMessageIdentifier<UIFocusSystem.MovementDidFailMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UITableView.SelectionDidChangeMessage> {
    @_alwaysEmitIntoClient public static var selectionDidChange:
        NotificationCenter.BaseMessageIdentifier<UITableView.SelectionDidChangeMessage> { Self() }
}

