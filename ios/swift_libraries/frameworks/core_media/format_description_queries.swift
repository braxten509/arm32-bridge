// Questions asked of a format description: how text is drawn and what the pictures match.
//
// Used by games that draw subtitles themselves or handle two-eye video.
// Uses the facts kept with the description and CoreMedia's matching calls.
//
// Main parts, in order: matching pictures and groups, text justification and box, style and fonts.

import CoreGraphics
import CoreVideo
import Foundation
@_exported import CoreMedia

extension CMFormatDescription.MediaSubType {
    public static let timeCode = CMFormatDescription.MediaSubType(rawValue: 0x74696D65)
}

extension CMFormatDescription {
    public static var extensionKeysCommonWithImageBuffers: [Extensions.Key] {
        let names = CMVideoFormatDescriptionGetExtensionKeysCommonWithImageBuffers() as [AnyObject]
        return names.compactMap { $0 as? String }.map { Extensions.Key(rawValue: $0 as CFString) }
    }

    public func matchesImageBuffer(_ imageBuffer: CVImageBuffer) -> Bool {
        CMVideoFormatDescriptionMatchesImageBuffer(self, imageBuffer: imageBuffer)
    }

    public var tagCollections: [[CMTag]]? { CoreMedia.tagCollections(of: self) }

    public func matchesTaggedBufferGroup(_ taggedBuffers: [CMTaggedBuffer]) -> Bool {
        taggedGroupMatches(self, taggedBuffers)
    }

    private func textNumber(_ key: Extensions.Key) throws -> Int {
        guard let number = extensions[key]?.propertyListRepresentation as? NSNumber else {
            throw CMFormatDescription.Error.valueNotAvailable
        }
        return number.intValue
    }

    private func textRecord(_ key: Extensions.Key) throws -> NSDictionary {
        guard let record = extensions[key]?.propertyListRepresentation as? NSDictionary else {
            throw CMFormatDescription.Error.valueNotAvailable
        }
        return record
    }

    public func displayFlags() throws -> Extensions.Value.TextDisplayFlags {
        Extensions.Value.TextDisplayFlags(rawValue: UInt32(truncatingIfNeeded: try textNumber(.displayFlags)))
    }

    public func justification() throws
        -> (horizontal: Extensions.Value.TextJustification, vertical: Extensions.Value.TextJustification) {
        // QuickTime text keeps one value for both directions of reading; 3GPP text keeps two.
        let across = try (try? textNumber(.horizontalJustification)) ?? textNumber(.textJustification)
        let down = (try? textNumber(.verticalJustification)) ?? 0
        return (
            Extensions.Value.TextJustification(rawValue: Int8(truncatingIfNeeded: across)),
            Extensions.Value.TextJustification(rawValue: Int8(truncatingIfNeeded: down))
        )
    }

    public func defaultTextBox(originIsAtTopLeft: Bool, heightOfTextTrack: CGFloat) throws -> CGRect {
        let box = try textRecord(.defaultTextBox)
        func edge(_ key: CFString) -> CGFloat { CGFloat((box[key as String] as? NSNumber)?.doubleValue ?? 0) }
        let top = edge(kCMTextFormatDescriptionRect_Top)
        let left = edge(kCMTextFormatDescriptionRect_Left)
        let bottom = edge(kCMTextFormatDescriptionRect_Bottom)
        let right = edge(kCMTextFormatDescriptionRect_Right)
        return CGRect(
            x: left, y: originIsAtTopLeft ? top : heightOfTextTrack - bottom, width: right - left,
            height: bottom - top)
    }

    public func defaultStyle() throws -> (
        localFontID: Int, bold: Bool, italic: Bool, underline: Bool, fontSize: CGFloat, colorComponents: [CGFloat]
    ) {
        let style = try textRecord(.defaultStyle)
        func number(_ key: CFString) -> Int { (style[key as String] as? NSNumber)?.intValue ?? 0 }
        let face = Extensions.Value.FontFace(
            rawValue: UInt8(truncatingIfNeeded: number(kCMTextFormatDescriptionStyle_FontFace)))
        let color = style[kCMTextFormatDescriptionStyle_ForegroundColor as String] as? NSDictionary
        let scale: CGFloat = mediaSubType == .qt ? 65535 : 255
        let parts = [
            kCMTextFormatDescriptionColor_Red, kCMTextFormatDescriptionColor_Green,
            kCMTextFormatDescriptionColor_Blue, kCMTextFormatDescriptionColor_Alpha,
        ].map { CGFloat((color?[$0 as String] as? NSNumber)?.doubleValue ?? 0) / scale }
        return (
            localFontID: number(kCMTextFormatDescriptionStyle_Font), bold: face.contains(.bold),
            italic: face.contains(.italic), underline: face.contains(.underline),
            fontSize: CGFloat(number(kCMTextFormatDescriptionStyle_FontSize)), colorComponents: parts
        )
    }

    public func fontName(localFontID: Int) throws -> String {
        if let name = (try? textRecord(.fontTable))?[String(localFontID)] as? String { return name }
        if let name = extensions[.defaultFontName]?.propertyListRepresentation as? String { return name }
        throw CMFormatDescription.Error.valueNotAvailable
    }
}
