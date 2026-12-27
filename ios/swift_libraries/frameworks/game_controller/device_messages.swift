// Notices about controllers, mice and keyboards that come and go, as typed messages.
//
// Used by games that watch for input devices with the notification center's messages.
// Uses the same notifications Objective-C programs watch.
//
// Main parts, in order: controllers, mice, keyboards, and the short names for watching.

import Foundation

extension GCController {
    public struct DidConnectMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = GCController

        public static var name: Notification.Name { .GCControllerDidConnect }

        public var controller: GCController

        public init(controller: GCController) { self.controller = controller }

        @MainActor public static func makeMessage(_ notification: Notification) -> GCController.DidConnectMessage? {
            guard let controller = notification.object as? GCController else { return nil }
            return GCController.DidConnectMessage(controller: controller)
        }
    }

    public struct DidDisconnectMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = GCController

        public static var name: Notification.Name { .GCControllerDidDisconnect }

        public var controller: GCController

        public init(controller: GCController) { self.controller = controller }

        @MainActor public static func makeMessage(_ notification: Notification) -> GCController.DidDisconnectMessage? {
            guard let controller = notification.object as? GCController else { return nil }
            return GCController.DidDisconnectMessage(controller: controller)
        }
    }

    public struct DidBecomeCurrentMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = GCController

        public static var name: Notification.Name { .GCControllerDidBecomeCurrent }

        public var controller: GCController

        public init(controller: GCController) { self.controller = controller }

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> GCController.DidBecomeCurrentMessage? {
            guard let controller = notification.object as? GCController else { return nil }
            return GCController.DidBecomeCurrentMessage(controller: controller)
        }
    }

    public struct DidStopBeingCurrentMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = GCController

        public static var name: Notification.Name { .GCControllerDidStopBeingCurrent }

        public var controller: GCController

        public init(controller: GCController) { self.controller = controller }

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> GCController.DidStopBeingCurrentMessage? {
            guard let controller = notification.object as? GCController else { return nil }
            return GCController.DidStopBeingCurrentMessage(controller: controller)
        }
    }
}

extension GCMouse {
    public struct DidConnectMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = GCMouse

        public static var name: Notification.Name { .GCMouseDidConnect }

        public var mouse: GCMouse

        public init(mouse: GCMouse) { self.mouse = mouse }

        @MainActor public static func makeMessage(_ notification: Notification) -> GCMouse.DidConnectMessage? {
            guard let mouse = notification.object as? GCMouse else { return nil }
            return GCMouse.DidConnectMessage(mouse: mouse)
        }
    }

    public struct DidDisconnectMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = GCMouse

        public static var name: Notification.Name { .GCMouseDidDisconnect }

        public var mouse: GCMouse

        public init(mouse: GCMouse) { self.mouse = mouse }

        @MainActor public static func makeMessage(_ notification: Notification) -> GCMouse.DidDisconnectMessage? {
            guard let mouse = notification.object as? GCMouse else { return nil }
            return GCMouse.DidDisconnectMessage(mouse: mouse)
        }
    }

    public struct DidBecomeCurrentMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = GCMouse

        public static var name: Notification.Name { .GCMouseDidBecomeCurrent }

        public var mouse: GCMouse

        public init(mouse: GCMouse) { self.mouse = mouse }

        @MainActor public static func makeMessage(_ notification: Notification) -> GCMouse.DidBecomeCurrentMessage? {
            guard let mouse = notification.object as? GCMouse else { return nil }
            return GCMouse.DidBecomeCurrentMessage(mouse: mouse)
        }
    }

    public struct DidStopBeingCurrentMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = GCMouse

        public static var name: Notification.Name { .GCMouseDidStopBeingCurrent }

        public var mouse: GCMouse

        public init(mouse: GCMouse) { self.mouse = mouse }

        @MainActor public static func makeMessage(_ notification: Notification) -> GCMouse.DidStopBeingCurrentMessage? {
            guard let mouse = notification.object as? GCMouse else { return nil }
            return GCMouse.DidStopBeingCurrentMessage(mouse: mouse)
        }
    }
}

extension GCKeyboard {
    public struct DidConnectMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = GCKeyboard

        public static var name: Notification.Name { .GCKeyboardDidConnect }

        public var keyboard: GCKeyboard

        public init(keyboard: GCKeyboard) { self.keyboard = keyboard }

        @MainActor public static func makeMessage(_ notification: Notification) -> GCKeyboard.DidConnectMessage? {
            guard let keyboard = notification.object as? GCKeyboard else { return nil }
            return GCKeyboard.DidConnectMessage(keyboard: keyboard)
        }
    }

    public struct DidDisconnectMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = GCKeyboard

        public static var name: Notification.Name { .GCKeyboardDidDisconnect }

        public var keyboard: GCKeyboard

        public init(keyboard: GCKeyboard) { self.keyboard = keyboard }

        @MainActor public static func makeMessage(_ notification: Notification) -> GCKeyboard.DidDisconnectMessage? {
            guard let keyboard = notification.object as? GCKeyboard else { return nil }
            return GCKeyboard.DidDisconnectMessage(keyboard: keyboard)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<GCController.DidConnectMessage> {
    @_alwaysEmitIntoClient public static var didConnect:
        NotificationCenter.BaseMessageIdentifier<GCController.DidConnectMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<GCController.DidDisconnectMessage> {
    @_alwaysEmitIntoClient public static var didDisconnect:
        NotificationCenter.BaseMessageIdentifier<GCController.DidDisconnectMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<GCController.DidBecomeCurrentMessage> {
    @_alwaysEmitIntoClient public static var didBecomeCurrent:
        NotificationCenter.BaseMessageIdentifier<GCController.DidBecomeCurrentMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<GCController.DidStopBeingCurrentMessage> {
    @_alwaysEmitIntoClient public static var didStopBeingCurrent:
        NotificationCenter.BaseMessageIdentifier<GCController.DidStopBeingCurrentMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<GCMouse.DidConnectMessage> {
    @_alwaysEmitIntoClient public static var didConnect:
        NotificationCenter.BaseMessageIdentifier<GCMouse.DidConnectMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<GCMouse.DidDisconnectMessage> {
    @_alwaysEmitIntoClient public static var didDisconnect:
        NotificationCenter.BaseMessageIdentifier<GCMouse.DidDisconnectMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<GCMouse.DidBecomeCurrentMessage> {
    @_alwaysEmitIntoClient public static var didBecomeCurrent:
        NotificationCenter.BaseMessageIdentifier<GCMouse.DidBecomeCurrentMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<GCMouse.DidStopBeingCurrentMessage> {
    @_alwaysEmitIntoClient public static var didStopBeingCurrent:
        NotificationCenter.BaseMessageIdentifier<GCMouse.DidStopBeingCurrentMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<GCKeyboard.DidConnectMessage> {
    @_alwaysEmitIntoClient public static var didConnect:
        NotificationCenter.BaseMessageIdentifier<GCKeyboard.DidConnectMessage> { .init() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<GCKeyboard.DidDisconnectMessage> {
    @_alwaysEmitIntoClient public static var didDisconnect:
        NotificationCenter.BaseMessageIdentifier<GCKeyboard.DidDisconnectMessage> { .init() }
}
