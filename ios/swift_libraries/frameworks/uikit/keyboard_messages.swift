// Converts UIKit notices into typed Foundation messages.
//
// Used by callers that observe keyboard changes.
// Uses NotificationCenter and the original notification payloads.
//
// Main parts, in order: messages and their observation names.

import Foundation

extension UIResponder {
    public struct KeyboardWillShowMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScreen
        public static var name: Notification.Name { Notification.Name("UIKeyboardWillShowNotification") }
        public var beginFrame: CGRect
        public var endFrame: CGRect
        public var animationDuration: TimeInterval
        public var animationCurve: UIView.AnimationCurve
        public var isLocal: Bool
        public var screen: UIScreen

        public init(
            beginFrame: CGRect,
            endFrame: CGRect,
            animationDuration: TimeInterval,
            animationCurve: UIView.AnimationCurve,
            isLocal: Bool,
            screen: UIScreen
        ) {
            self.beginFrame = beginFrame
            self.endFrame = endFrame
            self.animationDuration = animationDuration
            self.animationCurve = animationCurve
            self.isLocal = isLocal
            self.screen = screen
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let beginFrame = (notification.userInfo?["UIKeyboardFrameBeginUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let endFrame = (notification.userInfo?["UIKeyboardFrameEndUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let animationDuration = notification.userInfo?[
                "UIKeyboardAnimationDurationUserInfoKey"
            ] as? TimeInterval
            else { return nil }
            guard let animationCurve = (
                notification.userInfo?["UIKeyboardAnimationCurveUserInfoKey"] as? Int
            ).flatMap(UIView.AnimationCurve.init(rawValue:))
            else { return nil }
            guard let isLocal = notification.userInfo?["UIKeyboardIsLocalUserInfoKey"] as? Bool else { return nil }
            guard let screen = notification.object as? UIScreen else { return nil }
            return Self(
                beginFrame: beginFrame,
                endFrame: endFrame,
                animationDuration: animationDuration,
                animationCurve: animationCurve,
                isLocal: isLocal,
                screen: screen
            )
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            let info: [AnyHashable: Any] = [
                "UIKeyboardFrameBeginUserInfoKey": NSValue(cgRect: message.beginFrame),
                "UIKeyboardFrameEndUserInfoKey": NSValue(cgRect: message.endFrame),
                "UIKeyboardAnimationDurationUserInfoKey": message.animationDuration,
                "UIKeyboardAnimationCurveUserInfoKey": message.animationCurve.rawValue,
                "UIKeyboardIsLocalUserInfoKey": message.isLocal
            ]
            return Notification(name: name, object: message.screen, userInfo: info)
        }
    }

    public struct KeyboardDidShowMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScreen
        public static var name: Notification.Name { Notification.Name("UIKeyboardDidShowNotification") }
        public var beginFrame: CGRect
        public var endFrame: CGRect
        public var animationDuration: TimeInterval
        public var animationCurve: UIView.AnimationCurve
        public var isLocal: Bool
        public var screen: UIScreen

        public init(
            beginFrame: CGRect,
            endFrame: CGRect,
            animationDuration: TimeInterval,
            animationCurve: UIView.AnimationCurve,
            isLocal: Bool,
            screen: UIScreen
        ) {
            self.beginFrame = beginFrame
            self.endFrame = endFrame
            self.animationDuration = animationDuration
            self.animationCurve = animationCurve
            self.isLocal = isLocal
            self.screen = screen
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let beginFrame = (notification.userInfo?["UIKeyboardFrameBeginUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let endFrame = (notification.userInfo?["UIKeyboardFrameEndUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let animationDuration = notification.userInfo?[
                "UIKeyboardAnimationDurationUserInfoKey"
            ] as? TimeInterval
            else { return nil }
            guard let animationCurve = (
                notification.userInfo?["UIKeyboardAnimationCurveUserInfoKey"] as? Int
            ).flatMap(UIView.AnimationCurve.init(rawValue:))
            else { return nil }
            guard let isLocal = notification.userInfo?["UIKeyboardIsLocalUserInfoKey"] as? Bool else { return nil }
            guard let screen = notification.object as? UIScreen else { return nil }
            return Self(
                beginFrame: beginFrame,
                endFrame: endFrame,
                animationDuration: animationDuration,
                animationCurve: animationCurve,
                isLocal: isLocal,
                screen: screen
            )
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            let info: [AnyHashable: Any] = [
                "UIKeyboardFrameBeginUserInfoKey": NSValue(cgRect: message.beginFrame),
                "UIKeyboardFrameEndUserInfoKey": NSValue(cgRect: message.endFrame),
                "UIKeyboardAnimationDurationUserInfoKey": message.animationDuration,
                "UIKeyboardAnimationCurveUserInfoKey": message.animationCurve.rawValue,
                "UIKeyboardIsLocalUserInfoKey": message.isLocal
            ]
            return Notification(name: name, object: message.screen, userInfo: info)
        }
    }

    public struct KeyboardWillHideMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScreen
        public static var name: Notification.Name { Notification.Name("UIKeyboardWillHideNotification") }
        public var beginFrame: CGRect
        public var endFrame: CGRect
        public var animationDuration: TimeInterval
        public var animationCurve: UIView.AnimationCurve
        public var isLocal: Bool
        public var screen: UIScreen

        public init(
            beginFrame: CGRect,
            endFrame: CGRect,
            animationDuration: TimeInterval,
            animationCurve: UIView.AnimationCurve,
            isLocal: Bool,
            screen: UIScreen
        ) {
            self.beginFrame = beginFrame
            self.endFrame = endFrame
            self.animationDuration = animationDuration
            self.animationCurve = animationCurve
            self.isLocal = isLocal
            self.screen = screen
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let beginFrame = (notification.userInfo?["UIKeyboardFrameBeginUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let endFrame = (notification.userInfo?["UIKeyboardFrameEndUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let animationDuration = notification.userInfo?[
                "UIKeyboardAnimationDurationUserInfoKey"
            ] as? TimeInterval
            else { return nil }
            guard let animationCurve = (
                notification.userInfo?["UIKeyboardAnimationCurveUserInfoKey"] as? Int
            ).flatMap(UIView.AnimationCurve.init(rawValue:))
            else { return nil }
            guard let isLocal = notification.userInfo?["UIKeyboardIsLocalUserInfoKey"] as? Bool else { return nil }
            guard let screen = notification.object as? UIScreen else { return nil }
            return Self(
                beginFrame: beginFrame,
                endFrame: endFrame,
                animationDuration: animationDuration,
                animationCurve: animationCurve,
                isLocal: isLocal,
                screen: screen
            )
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            let info: [AnyHashable: Any] = [
                "UIKeyboardFrameBeginUserInfoKey": NSValue(cgRect: message.beginFrame),
                "UIKeyboardFrameEndUserInfoKey": NSValue(cgRect: message.endFrame),
                "UIKeyboardAnimationDurationUserInfoKey": message.animationDuration,
                "UIKeyboardAnimationCurveUserInfoKey": message.animationCurve.rawValue,
                "UIKeyboardIsLocalUserInfoKey": message.isLocal
            ]
            return Notification(name: name, object: message.screen, userInfo: info)
        }
    }

    public struct KeyboardDidHideMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScreen
        public static var name: Notification.Name { Notification.Name("UIKeyboardDidHideNotification") }
        public var beginFrame: CGRect
        public var endFrame: CGRect
        public var animationDuration: TimeInterval
        public var animationCurve: UIView.AnimationCurve
        public var isLocal: Bool
        public var screen: UIScreen

        public init(
            beginFrame: CGRect,
            endFrame: CGRect,
            animationDuration: TimeInterval,
            animationCurve: UIView.AnimationCurve,
            isLocal: Bool,
            screen: UIScreen
        ) {
            self.beginFrame = beginFrame
            self.endFrame = endFrame
            self.animationDuration = animationDuration
            self.animationCurve = animationCurve
            self.isLocal = isLocal
            self.screen = screen
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let beginFrame = (notification.userInfo?["UIKeyboardFrameBeginUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let endFrame = (notification.userInfo?["UIKeyboardFrameEndUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let animationDuration = notification.userInfo?[
                "UIKeyboardAnimationDurationUserInfoKey"
            ] as? TimeInterval
            else { return nil }
            guard let animationCurve = (
                notification.userInfo?["UIKeyboardAnimationCurveUserInfoKey"] as? Int
            ).flatMap(UIView.AnimationCurve.init(rawValue:))
            else { return nil }
            guard let isLocal = notification.userInfo?["UIKeyboardIsLocalUserInfoKey"] as? Bool else { return nil }
            guard let screen = notification.object as? UIScreen else { return nil }
            return Self(
                beginFrame: beginFrame,
                endFrame: endFrame,
                animationDuration: animationDuration,
                animationCurve: animationCurve,
                isLocal: isLocal,
                screen: screen
            )
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            let info: [AnyHashable: Any] = [
                "UIKeyboardFrameBeginUserInfoKey": NSValue(cgRect: message.beginFrame),
                "UIKeyboardFrameEndUserInfoKey": NSValue(cgRect: message.endFrame),
                "UIKeyboardAnimationDurationUserInfoKey": message.animationDuration,
                "UIKeyboardAnimationCurveUserInfoKey": message.animationCurve.rawValue,
                "UIKeyboardIsLocalUserInfoKey": message.isLocal
            ]
            return Notification(name: name, object: message.screen, userInfo: info)
        }
    }

    public struct KeyboardWillChangeFrameMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScreen
        public static var name: Notification.Name { Notification.Name("UIKeyboardWillChangeFrameNotification") }
        public var beginFrame: CGRect
        public var endFrame: CGRect
        public var animationDuration: TimeInterval
        public var animationCurve: UIView.AnimationCurve
        public var isLocal: Bool
        public var screen: UIScreen

        public init(
            beginFrame: CGRect,
            endFrame: CGRect,
            animationDuration: TimeInterval,
            animationCurve: UIView.AnimationCurve,
            isLocal: Bool,
            screen: UIScreen
        ) {
            self.beginFrame = beginFrame
            self.endFrame = endFrame
            self.animationDuration = animationDuration
            self.animationCurve = animationCurve
            self.isLocal = isLocal
            self.screen = screen
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let beginFrame = (notification.userInfo?["UIKeyboardFrameBeginUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let endFrame = (notification.userInfo?["UIKeyboardFrameEndUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let animationDuration = notification.userInfo?[
                "UIKeyboardAnimationDurationUserInfoKey"
            ] as? TimeInterval
            else { return nil }
            guard let animationCurve = (
                notification.userInfo?["UIKeyboardAnimationCurveUserInfoKey"] as? Int
            ).flatMap(UIView.AnimationCurve.init(rawValue:))
            else { return nil }
            guard let isLocal = notification.userInfo?["UIKeyboardIsLocalUserInfoKey"] as? Bool else { return nil }
            guard let screen = notification.object as? UIScreen else { return nil }
            return Self(
                beginFrame: beginFrame,
                endFrame: endFrame,
                animationDuration: animationDuration,
                animationCurve: animationCurve,
                isLocal: isLocal,
                screen: screen
            )
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            let info: [AnyHashable: Any] = [
                "UIKeyboardFrameBeginUserInfoKey": NSValue(cgRect: message.beginFrame),
                "UIKeyboardFrameEndUserInfoKey": NSValue(cgRect: message.endFrame),
                "UIKeyboardAnimationDurationUserInfoKey": message.animationDuration,
                "UIKeyboardAnimationCurveUserInfoKey": message.animationCurve.rawValue,
                "UIKeyboardIsLocalUserInfoKey": message.isLocal
            ]
            return Notification(name: name, object: message.screen, userInfo: info)
        }
    }

    public struct KeyboardDidChangeFrameMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIScreen
        public static var name: Notification.Name { Notification.Name("UIKeyboardDidChangeFrameNotification") }
        public var beginFrame: CGRect
        public var endFrame: CGRect
        public var animationDuration: TimeInterval
        public var animationCurve: UIView.AnimationCurve
        public var isLocal: Bool
        public var screen: UIScreen

        public init(
            beginFrame: CGRect,
            endFrame: CGRect,
            animationDuration: TimeInterval,
            animationCurve: UIView.AnimationCurve,
            isLocal: Bool,
            screen: UIScreen
        ) {
            self.beginFrame = beginFrame
            self.endFrame = endFrame
            self.animationDuration = animationDuration
            self.animationCurve = animationCurve
            self.isLocal = isLocal
            self.screen = screen
        }

        @MainActor public static func makeMessage(_ notification: Notification) -> Self? {
            guard let beginFrame = (notification.userInfo?["UIKeyboardFrameBeginUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let endFrame = (notification.userInfo?["UIKeyboardFrameEndUserInfoKey"] as? NSValue)?.cgRectValue
            else { return nil }
            guard let animationDuration = notification.userInfo?[
                "UIKeyboardAnimationDurationUserInfoKey"
            ] as? TimeInterval
            else { return nil }
            guard let animationCurve = (
                notification.userInfo?["UIKeyboardAnimationCurveUserInfoKey"] as? Int
            ).flatMap(UIView.AnimationCurve.init(rawValue:))
            else { return nil }
            guard let isLocal = notification.userInfo?["UIKeyboardIsLocalUserInfoKey"] as? Bool else { return nil }
            guard let screen = notification.object as? UIScreen else { return nil }
            return Self(
                beginFrame: beginFrame,
                endFrame: endFrame,
                animationDuration: animationDuration,
                animationCurve: animationCurve,
                isLocal: isLocal,
                screen: screen
            )
        }

        @MainActor public static func makeNotification(_ message: Self) -> Notification {
            let info: [AnyHashable: Any] = [
                "UIKeyboardFrameBeginUserInfoKey": NSValue(cgRect: message.beginFrame),
                "UIKeyboardFrameEndUserInfoKey": NSValue(cgRect: message.endFrame),
                "UIKeyboardAnimationDurationUserInfoKey": message.animationDuration,
                "UIKeyboardAnimationCurveUserInfoKey": message.animationCurve.rawValue,
                "UIKeyboardIsLocalUserInfoKey": message.isLocal
            ]
            return Notification(name: name, object: message.screen, userInfo: info)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardWillShowMessage> {
    @_alwaysEmitIntoClient public static var keyboardWillShow:
        NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardWillShowMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardDidShowMessage> {
    @_alwaysEmitIntoClient public static var keyboardDidShow:
        NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardDidShowMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardWillHideMessage> {
    @_alwaysEmitIntoClient public static var keyboardWillHide:
        NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardWillHideMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardDidHideMessage> {
    @_alwaysEmitIntoClient public static var keyboardDidHide:
        NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardDidHideMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardWillChangeFrameMessage> {
    @_alwaysEmitIntoClient public static var keyboardWillChangeFrame:
        NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardWillChangeFrameMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardDidChangeFrameMessage> {
    @_alwaysEmitIntoClient public static var keyboardDidChangeFrame:
        NotificationCenter.BaseMessageIdentifier<UIResponder.KeyboardDidChangeFrameMessage> { Self() }
}

