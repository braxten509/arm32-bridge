// Converts UIKit notices into typed Foundation messages.
//
// Used by callers that observe device changes.
// Uses NotificationCenter and the original notification payloads.
//
// Main parts, in order: messages and their observation names.

import Foundation

extension UIDevice {
    public struct BatteryLevelDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIDevice
        public static var name: Notification.Name { Notification.Name("UIDeviceBatteryLevelDidChangeNotification") }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct BatteryStateDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIDevice
        public static var name: Notification.Name { Notification.Name("UIDeviceBatteryStateDidChangeNotification") }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct OrientationDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIDevice
        public static var name: Notification.Name { Notification.Name("UIDeviceOrientationDidChangeNotification") }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct ProximityStateDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIDevice
        public static var name: Notification.Name { Notification.Name("UIDeviceProximityStateDidChangeNotification") }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }
}

extension UIScreen {
    public struct BrightnessDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScreen
        public static var name: Notification.Name { Notification.Name("UIScreenBrightnessDidChangeNotification") }
        public var screen: UIScreen

        public init(screen: UIScreen) {
            self.screen = screen
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let screen = notification.object as? UIScreen else { return nil }
            return Self(screen: screen)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.screen)
        }
    }

    public struct ModeDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScreen
        public static var name: Notification.Name { Notification.Name("UIScreenModeDidChangeNotification") }
        public var screen: UIScreen

        public init(screen: UIScreen) {
            self.screen = screen
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let screen = notification.object as? UIScreen else { return nil }
            return Self(screen: screen)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.screen)
        }
    }

    public struct CapturedDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScreen
        public static var name: Notification.Name { Notification.Name("UIScreenCapturedDidChangeNotification") }
        public var screen: UIScreen

        public init(screen: UIScreen) {
            self.screen = screen
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let screen = notification.object as? UIScreen else { return nil }
            return Self(screen: screen)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.screen)
        }
    }

    public struct ReferenceDisplayModeStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScreen
        public static var name: Notification.Name {
            Notification.Name("UIScreenReferenceDisplayModeStatusDidChangeNotification")
        }
        public var screen: UIScreen

        public init(screen: UIScreen) {
            self.screen = screen
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let screen = notification.object as? UIScreen else { return nil }
            return Self(screen: screen)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.screen)
        }
    }
}

extension UIContentSizeCategory {
    public struct DidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScreen
        public static var name: Notification.Name { Notification.Name("UIContentSizeCategoryDidChangeNotification") }
        public var contentSize: String
        public var screen: UIScreen

        public init(contentSize: String, screen: UIScreen) {
            self.contentSize = contentSize
            self.screen = screen
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let contentSize = notification.userInfo?["UIContentSizeCategoryNewValueKey"] as? String
            else { return nil }
            guard let screen = notification.object as? UIScreen else { return nil }
            return Self(contentSize: contentSize, screen: screen)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            let info: [AnyHashable: Any] = [
                "UIContentSizeCategoryNewValueKey": message.contentSize
            ]
            return Notification(name: name, object: message.screen, userInfo: info)
        }
    }
}

extension UITextInputMode {
    public struct CurrentInputModeDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UITextInputMode
        public static var name: Notification.Name {
            Notification.Name("UITextInputModeCurrentInputModeDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }
}

extension UIPointerLockState {
    public struct DidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIPointerLockState
        public static var name: Notification.Name { Notification.Name("UIPointerLockStateDidChangeNotification") }
        public var scene: UIScene
        public var pointerLockState: UIPointerLockState

        public init(scene: UIScene, pointerLockState: UIPointerLockState) {
            self.scene = scene
            self.pointerLockState = pointerLockState
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let scene = notification.userInfo?["scene"] as? UIScene else { return nil }
            guard let pointerLockState = notification.object as? UIPointerLockState else { return nil }
            return Self(scene: scene, pointerLockState: pointerLockState)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            let info: [AnyHashable: Any] = [
                "scene": message.scene
            ]
            return Notification(name: name, object: message.pointerLockState, userInfo: info)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIDevice.BatteryLevelDidChangeMessage> {
    @_alwaysEmitIntoClient public static var batteryLevelDidChange:
        NotificationCenter.BaseMessageIdentifier<UIDevice.BatteryLevelDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIDevice.BatteryStateDidChangeMessage> {
    @_alwaysEmitIntoClient public static var batteryStateDidChange:
        NotificationCenter.BaseMessageIdentifier<UIDevice.BatteryStateDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIDevice.OrientationDidChangeMessage> {
    @_alwaysEmitIntoClient public static var orientationDidChange:
        NotificationCenter.BaseMessageIdentifier<UIDevice.OrientationDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIDevice.ProximityStateDidChangeMessage> {
    @_alwaysEmitIntoClient public static var proximityStateDidChange:
        NotificationCenter.BaseMessageIdentifier<UIDevice.ProximityStateDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIScreen.BrightnessDidChangeMessage> {
    @_alwaysEmitIntoClient public static var brightnessDidChange:
        NotificationCenter.BaseMessageIdentifier<UIScreen.BrightnessDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIScreen.ModeDidChangeMessage> {
    @_alwaysEmitIntoClient public static var modeDidChange:
        NotificationCenter.BaseMessageIdentifier<UIScreen.ModeDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIScreen.CapturedDidChangeMessage> {
    @_alwaysEmitIntoClient public static var capturedDidChange:
        NotificationCenter.BaseMessageIdentifier<UIScreen.CapturedDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIScreen.ReferenceDisplayModeStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var referenceDisplayModeStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIScreen.ReferenceDisplayModeStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIContentSizeCategory.DidChangeMessage> {
    @_alwaysEmitIntoClient public static var contentSizeCategoryDidChange:
        NotificationCenter.BaseMessageIdentifier<UIContentSizeCategory.DidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIPointerLockState.DidChangeMessage> {
    @_alwaysEmitIntoClient public static var didChange:
        NotificationCenter.BaseMessageIdentifier<UIPointerLockState.DidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UITextInputMode.CurrentInputModeDidChangeMessage> {
    @_alwaysEmitIntoClient public static var currentInputModeDidChange:
        NotificationCenter.BaseMessageIdentifier<UITextInputMode.CurrentInputModeDidChangeMessage> { Self() }
}

