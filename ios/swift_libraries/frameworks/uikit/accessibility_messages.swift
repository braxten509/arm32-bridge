// Converts UIKit notices into typed Foundation messages.
//
// Used by callers that observe accessibility changes.
// Uses NotificationCenter and the original notification payloads.
//
// Main parts, in order: messages and their observation names.

import Foundation

extension UIAccessibility {
    public struct SwitchControlStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilitySwitchControlStatusDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct ElementFocusedMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityElementFocusedNotification")
        }
        public var element: AnyObject?

        public init(element: AnyObject?) {
            self.element = element
        }

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            let element = notification.userInfo?["UIAccessibilityFocusedElementKey"] as? AnyObject
            return Self(element: element)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Foundation.Notification {
            var info: [AnyHashable: Any] = [:]
            if let element = message.element { info["UIAccessibilityFocusedElementKey"] = element }
            return Foundation.Notification(name: name, object: nil, userInfo: info)
        }
    }

    public struct ReduceTransparencyStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityReduceTransparencyStatusDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct AnnouncementDidFinishMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityAnnouncementDidFinishNotification")
        }
        public var announcement: String
        public var wasSuccessful: Bool

        public init(announcement: String, wasSuccessful: Bool) {
            self.announcement = announcement
            self.wasSuccessful = wasSuccessful
        }

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            guard let announcement = notification.userInfo?["UIAccessibilityAnnouncementKeyStringValue"] as? String
            else { return nil }
            guard let wasSuccessful = notification.userInfo?["UIAccessibilityAnnouncementKeyWasSuccessful"] as? Bool
            else { return nil }
            return Self(announcement: announcement, wasSuccessful: wasSuccessful)
        }

        @MainActor public static func makeNotification(_ message: Self) -> Foundation.Notification {
            let info: [AnyHashable: Any] = [
                "UIAccessibilityAnnouncementKeyStringValue": message.announcement,
                "UIAccessibilityAnnouncementKeyWasSuccessful": message.wasSuccessful
            ]
            return Foundation.Notification(name: name, object: nil, userInfo: info)
        }
    }

    public struct BoldTextStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityBoldTextStatusDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct ClosedCaptioningStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityClosedCaptioningChanged")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct DarkerSystemColorsStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityDarkerSystemColorsStatusDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct GrayscaleStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityGrayscaleStatusDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct InvertColorsStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityInvertColorsChanged")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct AssistiveTouchStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityAssistiveTouchStatusDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct GuidedAccessStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityGuidedAccessStateChanged")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct MonoAudioStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityMonoAudioStatusChanged")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct SpeakScreenStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilitySpeakScreenStatusDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct SpeakSelectionStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilitySpeakSelectionStatusDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct HearingDevicePairedEarDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityHearingDevicePairedEarDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct ReduceMotionStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityReduceMotionStatusDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct ShakeToUndoDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityShakeToUndoDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct VoiceOverStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityVoiceOverTouchStatusChanged")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }

    public struct ButtonShapesEnabledStatusDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = UIAccessibility
        public static var name: Foundation.Notification.Name {
            Foundation.Notification.Name("UIAccessibilityButtonShapesEnabledStatusDidChangeNotification")
        }

        public init() {}

        @MainActor public static func makeMessage(_ notification: Foundation.Notification) -> Self? {
            Self()
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.SwitchControlStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var switchControlStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.SwitchControlStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.ElementFocusedMessage> {
    @_alwaysEmitIntoClient public static var elementFocused:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.ElementFocusedMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.ReduceTransparencyStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var reduceTransparencyStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.ReduceTransparencyStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.AnnouncementDidFinishMessage> {
    @_alwaysEmitIntoClient public static var announcementDidFinish:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.AnnouncementDidFinishMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.BoldTextStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var boldTextStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.BoldTextStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.ClosedCaptioningStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var closedCaptioningStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.ClosedCaptioningStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.DarkerSystemColorsStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var darkerSystemColorsStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.DarkerSystemColorsStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.GrayscaleStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var grayscaleStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.GrayscaleStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.InvertColorsStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var invertColorsStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.InvertColorsStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.AssistiveTouchStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var assistiveTouchStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.AssistiveTouchStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.GuidedAccessStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var guidedAccessStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.GuidedAccessStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.MonoAudioStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var monoAudioStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.MonoAudioStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.SpeakScreenStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var speakScreenStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.SpeakScreenStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.SpeakSelectionStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var speakSelectionStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.SpeakSelectionStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.HearingDevicePairedEarDidChangeMessage> {
    @_alwaysEmitIntoClient public static var hearingDevicePairedEarDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.HearingDevicePairedEarDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.ReduceMotionStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var reduceMotionStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.ReduceMotionStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.ShakeToUndoDidChangeMessage> {
    @_alwaysEmitIntoClient public static var shakeToUndoDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.ShakeToUndoDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.VoiceOverStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var voiceOverStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.VoiceOverStatusDidChangeMessage> { Self() }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<UIAccessibility.ButtonShapesEnabledStatusDidChangeMessage> {
    @_alwaysEmitIntoClient public static var buttonShapesEnabledStatusDidChange:
        NotificationCenter.BaseMessageIdentifier<UIAccessibility.ButtonShapesEnabledStatusDidChangeMessage> { Self() }
}

