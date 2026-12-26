// What the player set for easier use, such as "no blinking cursor".
//
// Used by games and by our SwiftUI and UIKit.
// Uses the C calls of Game Bridge's own accessibility library.
//
// Main parts, in order: the settings, news about changes, opening the settings page, and the older names.

@_exported import Accessibility
import Foundation

extension AccessibilitySettings {
    public static var prefersNonBlinkingTextInsertionIndicator: Bool { __AXPrefersNonBlinkingTextInsertionIndicator() }
    public static var prefersHorizontalTextLayout: Bool { __AXPrefersHorizontalTextLayout() }
    public static var animatedImagesEnabled: Bool { __AXAnimatedImagesEnabled() }
    public static var prefersActionSliderAlternative: Bool { __AXPrefersActionSliderAlternative() }
    public static var showBordersEnabled: Bool { __AXShowBordersEnabled() }

    public static var prefersHorizontalTextLayoutDidChangeNotification: Notification.Name {
        .__AXPrefersHorizontalTextLayoutDidChange
    }

    public static var animatedImagesEnabledDidChangeNotification: Notification.Name {
        .__AXAnimatedImagesEnabledDidChange
    }
}

extension AccessibilitySettings {
    public struct ApplicationAccessibilityEnabledDidChangeMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = AccessibilitySettings
        public static var name: Notification.Name { applicationAccessibilityEnabledDidChangeNotification }

        public init() {}

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> ApplicationAccessibilityEnabledDidChangeMessage? {
            ApplicationAccessibilityEnabledDidChangeMessage()
        }
    }
}

extension NotificationCenter.MessageIdentifier
where
    Self == NotificationCenter.BaseMessageIdentifier<
        AccessibilitySettings.ApplicationAccessibilityEnabledDidChangeMessage
    >
{
    @_alwaysEmitIntoClient public static var applicationAccessibilityEnabledDidChange:
        NotificationCenter.BaseMessageIdentifier<
            AccessibilitySettings.ApplicationAccessibilityEnabledDidChangeMessage
        >
    { .init() }
}

extension AccessibilitySettings {
    /// Opens the page of the phone's settings where a feature is.
    public static func openSettings(for feature: Feature) async throws {
        try await withCheckedThrowingContinuation { (waiting: CheckedContinuation<Void, any Error>) in
            __AXOpenSettingsFeature(feature) { problem in
                if let problem { waiting.resume(throwing: problem) } else { waiting.resume() }
            }
        }
    }

    public static func canOpenSettings(for feature: Feature) -> Bool { __AXOpenSettingsFeatureIsSupported(feature) }
}

public func AXPrefersHorizontalTextLayout() -> Bool { __AXPrefersHorizontalTextLayout() }
public func AXAnimatedImagesEnabled() -> Bool { __AXAnimatedImagesEnabled() }

extension NSNotification.Name {
    public static var AXPrefersHorizontalTextLayoutDidChange: NSNotification.Name {
        .__AXPrefersHorizontalTextLayoutDidChange
    }

    public static var AXAnimatedImagesEnabledDidChange: NSNotification.Name { .__AXAnimatedImagesEnabledDidChange }
}
