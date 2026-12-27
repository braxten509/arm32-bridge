// Converts UIKit notices into typed Foundation messages.
//
// Used by callers that observe application changes.
// Uses NotificationCenter and the original notification payloads.
//
// Main parts, in order: messages and their observation names.

import Foundation

extension UIApplication {
    public struct DidFinishLaunchingMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name { Notification.Name("UIApplicationDidFinishLaunchingNotification") }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct DidBecomeActiveMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name { Notification.Name("UIApplicationDidBecomeActiveNotification") }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct DidEnterBackgroundMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name { Notification.Name("UIApplicationDidEnterBackgroundNotification") }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct WillEnterForegroundMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name { Notification.Name("UIApplicationWillEnterForegroundNotification") }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct WillResignActiveMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name { Notification.Name("UIApplicationWillResignActiveNotification") }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct WillTerminateMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name { Notification.Name("UIApplicationWillTerminateNotification") }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct DidReceiveMemoryWarningMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name {
            Notification.Name("UIApplicationDidReceiveMemoryWarningNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct SignificantTimeChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name {
            Notification.Name("UIApplicationSignificantTimeChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct BackgroundRefreshStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name {
            Notification.Name("UIApplicationBackgroundRefreshStatusDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct UserDidTakeScreenshotMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name {
            Notification.Name("UIApplicationUserDidTakeScreenshotNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct ProtectedDataDidBecomeAvailableMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name {
            Notification.Name("UIApplicationProtectedDataDidBecomeAvailableNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct ProtectedDataWillBecomeUnavailableMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name {
            Notification.Name("UIApplicationProtectedDataWillBecomeUnavailableNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }

    public struct SystemPrefersReducedResourceUsageDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIApplication
        public static var name: Notification.Name {
            Notification.Name("UIApplicationSystemPrefersReducedResourceUsageDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            Self()
        }
    }
}

extension UIWindow {
    public struct DidBecomeVisibleMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIWindow
        public static var name: Notification.Name { Notification.Name("UIWindowDidBecomeVisibleNotification") }
        public var window: UIWindow

        public init(window: UIWindow) {
            self.window = window
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let window = notification.object as? UIWindow else { return nil }
            return Self(window: window)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.window)
        }
    }

    public struct DidBecomeHiddenMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIWindow
        public static var name: Notification.Name { Notification.Name("UIWindowDidBecomeHiddenNotification") }
        public var window: UIWindow

        public init(window: UIWindow) {
            self.window = window
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let window = notification.object as? UIWindow else { return nil }
            return Self(window: window)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.window)
        }
    }

    public struct DidBecomeKeyMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIWindow
        public static var name: Notification.Name { Notification.Name("UIWindowDidBecomeKeyNotification") }
        public var window: UIWindow

        public init(window: UIWindow) {
            self.window = window
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let window = notification.object as? UIWindow else { return nil }
            return Self(window: window)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.window)
        }
    }

    public struct DidResignKeyMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIWindow
        public static var name: Notification.Name { Notification.Name("UIWindowDidResignKeyNotification") }
        public var window: UIWindow

        public init(window: UIWindow) {
            self.window = window
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let window = notification.object as? UIWindow else { return nil }
            return Self(window: window)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.window)
        }
    }
}

extension UIScene {
    public struct SystemProtectionDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScene
        public static var name: Notification.Name { Notification.Name("UISceneSystemProtectionDidChangeNotification") }
        public var scene: UIScene

        public init(scene: UIScene) {
            self.scene = scene
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let scene = notification.object as? UIScene else { return nil }
            return Self(scene: scene)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.scene)
        }
    }

    public struct WillConnectMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScene
        public static var name: Notification.Name { Notification.Name("UISceneWillConnectNotification") }
        public var scene: UIScene

        public init(scene: UIScene) {
            self.scene = scene
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let scene = notification.object as? UIScene else { return nil }
            return Self(scene: scene)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.scene)
        }
    }

    public struct WillEnterForegroundMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScene
        public static var name: Notification.Name { Notification.Name("UISceneWillEnterForegroundNotification") }
        public var scene: UIScene

        public init(scene: UIScene) {
            self.scene = scene
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let scene = notification.object as? UIScene else { return nil }
            return Self(scene: scene)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.scene)
        }
    }

    public struct DidActivateMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScene
        public static var name: Notification.Name { Notification.Name("UISceneDidActivateNotification") }
        public var scene: UIScene

        public init(scene: UIScene) {
            self.scene = scene
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let scene = notification.object as? UIScene else { return nil }
            return Self(scene: scene)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.scene)
        }
    }

    public struct WillDeactivateMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScene
        public static var name: Notification.Name { Notification.Name("UISceneWillDeactivateNotification") }
        public var scene: UIScene

        public init(scene: UIScene) {
            self.scene = scene
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let scene = notification.object as? UIScene else { return nil }
            return Self(scene: scene)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.scene)
        }
    }

    public struct DidEnterBackgroundMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScene
        public static var name: Notification.Name { Notification.Name("UISceneDidEnterBackgroundNotification") }
        public var scene: UIScene

        public init(scene: UIScene) {
            self.scene = scene
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let scene = notification.object as? UIScene else { return nil }
            return Self(scene: scene)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            return Notification(name: name, object: message.scene)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIScene.SystemProtectionDidChangeMessage> {
    @_alwaysEmitIntoClient public static var systemProtectionDidChange:
        NotificationCenter.BaseMessageIdentifier<UIScene.SystemProtectionDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIScene.WillConnectMessage> {
    @_alwaysEmitIntoClient public static var willConnect:
        NotificationCenter.BaseMessageIdentifier<UIScene.WillConnectMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIScene.WillEnterForegroundMessage> {
    @_alwaysEmitIntoClient public static var willEnterForeground:
        NotificationCenter.BaseMessageIdentifier<UIScene.WillEnterForegroundMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIScene.DidActivateMessage> {
    @_alwaysEmitIntoClient public static var didActivate:
        NotificationCenter.BaseMessageIdentifier<UIScene.DidActivateMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIScene.WillDeactivateMessage> {
    @_alwaysEmitIntoClient public static var willDeactivate:
        NotificationCenter.BaseMessageIdentifier<UIScene.WillDeactivateMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIScene.DidEnterBackgroundMessage> {
    @_alwaysEmitIntoClient public static var didEnterBackground:
        NotificationCenter.BaseMessageIdentifier<UIScene.DidEnterBackgroundMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.DidFinishLaunchingMessage> {
    @_alwaysEmitIntoClient public static var didFinishLaunching:
        NotificationCenter.BaseMessageIdentifier<UIApplication.DidFinishLaunchingMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.DidBecomeActiveMessage> {
    @_alwaysEmitIntoClient public static var didBecomeActive:
        NotificationCenter.BaseMessageIdentifier<UIApplication.DidBecomeActiveMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.DidEnterBackgroundMessage> {
    @_alwaysEmitIntoClient public static var didEnterBackground:
        NotificationCenter.BaseMessageIdentifier<UIApplication.DidEnterBackgroundMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.WillEnterForegroundMessage> {
    @_alwaysEmitIntoClient public static var willEnterForeground:
        NotificationCenter.BaseMessageIdentifier<UIApplication.WillEnterForegroundMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.WillResignActiveMessage> {
    @_alwaysEmitIntoClient public static var willResignActive:
        NotificationCenter.BaseMessageIdentifier<UIApplication.WillResignActiveMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.WillTerminateMessage> {
    @_alwaysEmitIntoClient public static var willTerminate:
        NotificationCenter.BaseMessageIdentifier<UIApplication.WillTerminateMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.DidReceiveMemoryWarningMessage> {
    @_alwaysEmitIntoClient public static var didReceiveMemoryWarning:
        NotificationCenter.BaseMessageIdentifier<UIApplication.DidReceiveMemoryWarningMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.SignificantTimeChangeMessage> {
    @_alwaysEmitIntoClient public static var significantTimeChange:
        NotificationCenter.BaseMessageIdentifier<UIApplication.SignificantTimeChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.BackgroundRefreshStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var backgroundRefreshStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIApplication.BackgroundRefreshStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.UserDidTakeScreenshotMessage> {
    @_alwaysEmitIntoClient public static var userDidTakeScreenshot:
        NotificationCenter.BaseMessageIdentifier<UIApplication.UserDidTakeScreenshotMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.ProtectedDataDidBecomeAvailableMessage> {
    @_alwaysEmitIntoClient public static var protectedDataDidBecomeAvailable:
        NotificationCenter.BaseMessageIdentifier<UIApplication.ProtectedDataDidBecomeAvailableMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIApplication.ProtectedDataWillBecomeUnavailableMessage> {
    @_alwaysEmitIntoClient public static var protectedDataWillBecomeUnavailable:
        NotificationCenter.BaseMessageIdentifier<UIApplication.ProtectedDataWillBecomeUnavailableMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where
    Self == NotificationCenter.BaseMessageIdentifier<UIApplication.SystemPrefersReducedResourceUsageDidChangeMessage> {
    @_alwaysEmitIntoClient public static var systemPrefersReducedResourceUsageDidChange:
        NotificationCenter.BaseMessageIdentifier<UIApplication.SystemPrefersReducedResourceUsageDidChangeMessage> {
            Self()
        }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIWindow.DidBecomeVisibleMessage> {
    @_alwaysEmitIntoClient public static var didBecomeVisible:
        NotificationCenter.BaseMessageIdentifier<UIWindow.DidBecomeVisibleMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIWindow.DidBecomeHiddenMessage> {
    @_alwaysEmitIntoClient public static var didBecomeHidden:
        NotificationCenter.BaseMessageIdentifier<UIWindow.DidBecomeHiddenMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIWindow.DidBecomeKeyMessage> {
    @_alwaysEmitIntoClient public static var didBecomeKey:
        NotificationCenter.BaseMessageIdentifier<UIWindow.DidBecomeKeyMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIWindow.DidResignKeyMessage> {
    @_alwaysEmitIntoClient public static var didResignKey:
        NotificationCenter.BaseMessageIdentifier<UIWindow.DidResignKeyMessage> { Self() }
}

