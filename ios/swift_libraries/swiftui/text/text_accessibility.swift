// Sets how a screen reader describes and speaks text.
//
// Used by Text and the UIKit view that presents its accessibility label.
// Uses attributed labels to keep speech settings with the words.
//
// Main parts, in order: heading levels, content types, and speech modifiers.

import Foundation

@frozen
public enum AccessibilityHeadingLevel: UInt {
    case unspecified, h1, h2, h3, h4, h5, h6
}

public struct AccessibilityTextContentType: Sendable, Equatable {
    let name: String
    public static let plain = Self(name: "plain")
    public static let console = Self(name: "console")
    public static let fileSystem = Self(name: "fileSystem")
    public static let messaging = Self(name: "messaging")
    public static let narrative = Self(name: "narrative")
    public static let sourceCode = Self(name: "sourceCode")
    public static let spreadsheet = Self(name: "spreadsheet")
    public static let wordProcessing = Self(name: "wordProcessing")
}

extension Text {
    nonisolated public func accessibilityHeading(_ level: AccessibilityHeadingLevel) -> Text {
        adding(.heading(level))
    }

    nonisolated public func accessibilityTextContentType(_ value: AccessibilityTextContentType) -> Text {
        adding(.accessibilityType(value))
    }

    public func speechAlwaysIncludesPunctuation(_ value: Bool = true) -> Text {
        adding(.speech("UIAccessibilitySpeechAttributePunctuation", AnyHashable(value)))
    }
    public func speechSpellsOutCharacters(_ value: Bool = true) -> Text {
        adding(.speech("UIAccessibilitySpeechAttributeSpellOut", AnyHashable(value)))
    }
    public func speechAdjustedPitch(_ value: Double) -> Text {
        adding(.speech("UIAccessibilitySpeechAttributePitch", AnyHashable(max(0.5, min(value, 2)))))
    }
    public func speechAnnouncementsQueued(_ value: Bool = true) -> Text {
        adding(.speech("UIAccessibilitySpeechAttributeQueueAnnouncement", AnyHashable(value)))
    }
}
