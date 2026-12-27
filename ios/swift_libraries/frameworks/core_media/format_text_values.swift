// The values that describe how subtitle and time code text is drawn.
//
// Used by games that build text formats for subtitles.
// Uses CoreMedia's text keys.
//
// Main parts, in order: colours and fonts, default styles, flags and justification, time code names.

import CoreGraphics
import Foundation
@_exported import CoreMedia

extension CMFormatDescription.Extensions.Value {
    private static func color(_ parts: [CGFloat], scale: CGFloat) -> Self {
        let keys = [
            kCMTextFormatDescriptionColor_Red, kCMTextFormatDescriptionColor_Green,
            kCMTextFormatDescriptionColor_Blue, kCMTextFormatDescriptionColor_Alpha,
        ]
        let numbers = parts.map { NSNumber(value: Int((min(max($0, 0), 1) * scale).rounded())) }
        return Self(Dictionary(uniqueKeysWithValues: zip(keys.map { $0 as String }, numbers)) as NSDictionary)
    }

    public static func qtTextColor(red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) -> Self {
        color([red, green, blue, alpha], scale: 65535)
    }

    public static func mobile3GPPTextColor(red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) -> Self {
        color([red, green, blue, alpha], scale: 255)
    }

    public static func fontTable(_ fontTable: [Int: String]) -> Self {
        Self(Dictionary(uniqueKeysWithValues: fontTable.map { (String($0.key), $0.value) }) as NSDictionary)
    }

    public struct FontFace: OptionSet, _CMObjectiveCBridgeableWithRawValue, Sendable {
        public typealias _ObjectiveCType = NSNumber
        public var rawValue: UInt8

        public init(rawValue: UInt8) { self.rawValue = rawValue }

        public static let bold = FontFace(rawValue: 1)
        public static let italic = FontFace(rawValue: 2)
        public static let underline = FontFace(rawValue: 4)
        public static let all: FontFace = [.bold, .italic, .underline]
    }

    private static func style(
        _ numbers: [(CFString, Int)], _ fontFace: FontFace, _ foregroundColor: Self, _ fontName: String?
    ) -> Self {
        var entries: [String: Any] = [:]
        for (key, number) in numbers { entries[key as String] = NSNumber(value: number) }
        entries[kCMTextFormatDescriptionStyle_FontFace as String] = NSNumber(value: fontFace.rawValue)
        entries[kCMTextFormatDescriptionStyle_ForegroundColor as String] = foregroundColor.propertyListRepresentation
        entries[kCMTextFormatDescriptionExtension_DefaultFontName as String] = fontName
        return Self(entries as NSDictionary)
    }

    public static func qtTextDefaultStyle(
        startChar: Int, height: Int, ascent: Int, localFontID: Int, fontFace: FontFace, fontSize: Int,
        foregroundColor: Self, defaultFontName: String?
    ) -> Self {
        style(
            [
                (kCMTextFormatDescriptionStyle_StartChar, startChar),
                (kCMTextFormatDescriptionStyle_Height, height), (kCMTextFormatDescriptionStyle_Ascent, ascent),
                (kCMTextFormatDescriptionStyle_Font, localFontID),
                (kCMTextFormatDescriptionStyle_FontSize, fontSize),
            ], fontFace, foregroundColor, defaultFontName)
    }

    public static func mobile3GPPTextDefaultStyle(
        startChar: Int, endChar: Int, localFontID: Int, fontFace: FontFace, fontSize: Int, foregroundColor: Self
    ) -> Self {
        style(
            [
                (kCMTextFormatDescriptionStyle_StartChar, startChar),
                (kCMTextFormatDescriptionStyle_EndChar, endChar),
                (kCMTextFormatDescriptionStyle_Font, localFontID),
                (kCMTextFormatDescriptionStyle_FontSize, fontSize),
            ], fontFace, foregroundColor, nil)
    }

    public static func textRect(top: Int, left: Int, bottom: Int, right: Int) -> Self {
        Self(
            [
                kCMTextFormatDescriptionRect_Top as String: NSNumber(value: top),
                kCMTextFormatDescriptionRect_Left as String: NSNumber(value: left),
                kCMTextFormatDescriptionRect_Bottom as String: NSNumber(value: bottom),
                kCMTextFormatDescriptionRect_Right as String: NSNumber(value: right),
            ] as NSDictionary)
    }

    public struct TextDisplayFlags: _CMObjectiveCBridgeableWithRawValue, Sendable {
        public typealias _ObjectiveCType = NSNumber
        public var rawValue: CMTextDisplayFlags

        public init(rawValue: CMTextDisplayFlags) { self.rawValue = rawValue }

        private static func flag<Code: BinaryInteger>(_ code: Code) -> TextDisplayFlags {
            TextDisplayFlags(rawValue: CMTextDisplayFlags(truncatingIfNeeded: code))
        }

        public static let scrollIn = flag(kCMTextDisplayFlag_scrollIn)
        public static let scrollOut = flag(kCMTextDisplayFlag_scrollOut)
        public static let scrollDirectionMask = flag(kCMTextDisplayFlag_scrollDirectionMask)
        public static let scrollDirection_bottomToTop = flag(kCMTextDisplayFlag_scrollDirection_bottomToTop)
        public static let scrollDirection_rightToLeft = flag(kCMTextDisplayFlag_scrollDirection_rightToLeft)
        public static let scrollDirection_topToBottom = flag(kCMTextDisplayFlag_scrollDirection_topToBottom)
        public static let scrollDirection_leftToRight = flag(kCMTextDisplayFlag_scrollDirection_leftToRight)
        public static let continuousKaraoke = flag(kCMTextDisplayFlag_continuousKaraoke)
        public static let writeTextVertically = flag(kCMTextDisplayFlag_writeTextVertically)
        public static let fillTextRegion = flag(kCMTextDisplayFlag_fillTextRegion)
        public static let obeySubtitleFormatting = flag(kCMTextDisplayFlag_obeySubtitleFormatting)
        public static let forcedSubtitlesPresent = flag(kCMTextDisplayFlag_forcedSubtitlesPresent)
        public static let allSubtitlesForced = flag(kCMTextDisplayFlag_allSubtitlesForced)

        public var scrollDirection: TextDisplayFlags {
            TextDisplayFlags(rawValue: rawValue & Self.scrollDirectionMask.rawValue)
        }
    }

    public static func textDisplayFlags(_ textDisplayFlags: Set<TextDisplayFlags>) -> Self {
        Self(NSNumber(value: textDisplayFlags.reduce(0) { $0 | UInt32($1.rawValue) }))
    }

    public struct TextJustification: _CMObjectiveCBridgeableWithRawValue, Sendable {
        public typealias _ObjectiveCType = NSNumber
        public var rawValue: Int8

        public init(rawValue: Int8) { self.rawValue = rawValue }

        public static let left = TextJustification(rawValue: 0)
        public static let top = TextJustification(rawValue: 0)
        public static let centered = TextJustification(rawValue: 1)
        public static let bottom = TextJustification(rawValue: -1)
        public static let right = TextJustification(rawValue: -1)
    }

    public static func textJustification(_ textJustification: TextJustification) -> Self {
        Self(NSNumber(value: textJustification.rawValue))
    }

    public static func sourceReferenceName(value: String, langCode: Int) -> Self {
        Self(
            [
                kCMTimeCodeFormatDescriptionKey_Value as String: value,
                kCMTimeCodeFormatDescriptionKey_LangCode as String: NSNumber(value: langCode),
            ] as NSDictionary)
    }
}
