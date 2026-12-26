// What text can say to a screen reader, such as "this is a heading" or "spell this out".
//
// Used by games, by attributed strings, and by our UIKit and SwiftUI.
// Uses Foundation's attribute system; the names are the ones UIKit's Objective-C side uses.
//
// Main parts, in order: the set of keys, its short names, and the keys one by one.

@_exported import Accessibility
import Foundation

extension AttributeScopes {
    public var accessibility: AccessibilityAttributes.Type { AccessibilityAttributes.self }

    public struct AccessibilityAttributes: AttributeScope {
        public let accessibilityHeadingLevel: HeadingLevelAttribute
        public let accessibilityTextCustom: TextCustomAttribute
        public let accessibilityTextualContext: TextualContextAttribute
        public let accessibilitySpeechIncludesPunctuation: IncludesPunctuationAttribute
        public let accessibilitySpeechAdjustedPitch: AdjustedPitchAttribute
        public let accessibilitySpeechSpellsOutCharacters: SpellOutAttribute
        public let accessibilitySpeechAnnouncementsQueued: QueueAnnouncementAttribute
        public let accessibilitySpeechPhoneticNotation: IPANotationAttribute
        public let accessibilitySpeechAnnouncementPriority: AnnouncementPriorityAttribute
        public let accessibilitySpeechSSML: SpeechSSMLAttribute

        public typealias DecodingConfiguration = AttributeScopeCodableConfiguration
        public typealias EncodingConfiguration = AttributeScopeCodableConfiguration
    }
}

extension AttributeDynamicLookup {
    public subscript<T: AttributedStringKey>(
        dynamicMember keyPath: KeyPath<AttributeScopes.AccessibilityAttributes, T>
    ) -> T {
        self[T.self]
    }
}

/// A key of this set that Markdown text may hold too.
public typealias _SpokenTextKey = CodableAttributedStringKey & MarkdownDecodableAttributedStringKey

extension AttributeScopes.AccessibilityAttributes {
    @frozen public enum HeadingLevelAttribute: _SpokenTextKey, ObjectiveCConvertibleAttributedStringKey {
        public typealias Value = HeadingLevel
        public typealias ObjectiveCValue = NSNumber
        public static var name: String { "UIAccessibilityTextAttributeHeadingLevel" }
        public static let markdownName = "accessibilityHeadingLevel"

        public enum HeadingLevel: Int, Codable, Sendable { case unspecified, h1, h2, h3, h4, h5, h6 }

        public static func decodeMarkdown(from decoder: any Decoder) throws -> HeadingLevel {
            let number = try decoder.singleValueContainer().decode(Int.self)
            return HeadingLevel(rawValue: number) ?? .unspecified
        }

        public static func objectiveCValue(for value: HeadingLevel) throws -> NSNumber {
            NSNumber(value: value.rawValue)
        }

        public static func value(for object: NSNumber) throws -> HeadingLevel {
            guard let level = HeadingLevel(rawValue: object.intValue) else { throw CocoaError(.coderInvalidValue) }
            return level
        }
    }

    @frozen public enum TextCustomAttribute: _SpokenTextKey {
        public typealias Value = [String]
        public static var name: String { "UIAccessibilityTextAttributeCustom" }
        public static let markdownName = "accessibilityTextCustom"
    }

    @frozen public enum TextualContextAttribute: _SpokenTextKey, ObjectiveCConvertibleAttributedStringKey {
        public typealias Value = TextualContext
        public typealias ObjectiveCValue = NSString
        public static var name: String { "UIAccessibilityTextAttributeContext" }
        public static let markdownName = "accessibilityTextualContext"
        private static let objectiveStart = "UIAccessibilityTextualContext"

        public enum TextualContext: String, Codable, Sendable {
            case plain, console, fileSystem, messaging, narrative, sourceCode, spreadsheet, wordProcessing
        }

        public static func decodeMarkdown(from decoder: any Decoder) throws -> TextualContext {
            let text = try decoder.singleValueContainer().decode(String.self)
            guard let context = TextualContext(rawValue: text) else { throw unknown("context", text, decoder) }
            return context
        }

        public static func objectiveCValue(for value: TextualContext) throws -> NSString {
            (objectiveStart + startingLarge(value.rawValue)) as NSString
        }

        public static func value(for object: NSString) throws -> TextualContext {
            let text = String(object)
            guard text.hasPrefix(objectiveStart),
                let context = TextualContext(rawValue: startingSmall(text.dropFirst(objectiveStart.count)))
            else { throw CocoaError(.coderInvalidValue) }
            return context
        }
    }

    @frozen public enum IncludesPunctuationAttribute: _SpokenTextKey {
        public typealias Value = Bool
        public static var name: String { "UIAccessibilitySpeechAttributePunctuation" }
        public static let markdownName = "accessibilitySpeechIncludesPunctuation"
    }

    @frozen public enum AdjustedPitchAttribute: _SpokenTextKey, ObjectiveCConvertibleAttributedStringKey {
        public typealias Value = Double
        public typealias ObjectiveCValue = NSNumber
        public static var name: String { "UIAccessibilitySpeechAttributePitch" }
        public static let markdownName = "accessibilitySpeechAdjustedPitch"

        /// Ours counts from 0, the phone's from 1.
        public static func objectiveCValue(for value: Double) throws -> NSNumber { NSNumber(value: value + 1) }
        public static func value(for object: NSNumber) throws -> Double { object.doubleValue - 1 }
    }

    @frozen public enum SpellOutAttribute: _SpokenTextKey {
        public typealias Value = Bool
        public static var name: String { "UIAccessibilitySpeechAttributeSpellOut" }
        public static let markdownName = "accessibilitySpeechSpellsOutCharacters"
    }

    @frozen public enum QueueAnnouncementAttribute: _SpokenTextKey {
        public typealias Value = Bool
        public static var name: String { "UIAccessibilitySpeechAttributeQueueAnnouncement" }
        public static let markdownName = "accessibilitySpeechAnnouncementsQueued"
    }

    @frozen public enum IPANotationAttribute: _SpokenTextKey {
        public typealias Value = String
        public static var name: String { "UIAccessibilitySpeechAttributeIPANotation" }
        public static let markdownName = "accessibilitySpeechPhoneticNotation"
    }

    @frozen public enum AnnouncementPriorityAttribute: _SpokenTextKey, ObjectiveCConvertibleAttributedStringKey {
        public typealias Value = AnnouncementPriority
        public typealias ObjectiveCValue = NSString
        public static var name: String { "UIAccessibilitySpeechAttributeAnnouncementPriority" }
        public static let markdownName = "accessibilitySpeechAnnouncementPriority"
        private static let objectiveStart = "UIAccessibilityPriority"

        public enum AnnouncementPriority: String, Codable, Sendable { case low, `default`, high }

        public static func objectiveCValue(for value: AnnouncementPriority) throws -> NSString {
            (objectiveStart + startingLarge(value.rawValue)) as NSString
        }

        public static func value(for object: NSString) throws -> AnnouncementPriority {
            let text = String(object)
            guard text.hasPrefix(objectiveStart),
                let priority = AnnouncementPriority(rawValue: startingSmall(text.dropFirst(objectiveStart.count)))
            else { throw CocoaError(.coderInvalidValue) }
            return priority
        }
    }

    @frozen public enum SpeechSSMLAttribute: _SpokenTextKey {
        public typealias Value = String
        public static var name: String { "UIAccessibilitySpeechAttributeSSML" }
        public static let markdownName = "accessibilitySpeechSSML"
    }
}

private func startingLarge(_ text: String) -> String { text.prefix(1).uppercased() + text.dropFirst() }
private func startingSmall(_ text: Substring) -> String { text.prefix(1).lowercased() + text.dropFirst() }

private func unknown(_ what: String, _ value: Any, _ decoder: any Decoder) -> DecodingError {
    let context = DecodingError.Context(codingPath: decoder.codingPath, debugDescription: "Unknown \(what): \(value)")
    return .dataCorrupted(context)
}
