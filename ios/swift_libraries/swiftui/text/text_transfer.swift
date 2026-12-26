// Shares rich text and images with other apps.
//
// Used by drag and drop, sharing, and rich text editors.
// Uses the system's rich text, plain text, and image data types.
//
// Main parts, in order: rich text transfer, style restoration, and image transfer.

import CoreTransferable
import Foundation
import UIKit
import UniformTypeIdentifiers

extension AttributedTextFormatting {
    public struct Transferable: CoreTransferable.Transferable, Sendable {
        let text: AttributedString
        private let richText: Data?

        public init(text: AttributedString, in environment: EnvironmentValues) {
            var text = text
            environment.attributedTextDefinition?(&text)
            self.text = text
            let runs = attributedRuns(text, environment, TextRunStyle(environment), Date())
            richText = try? runs.data(
                from: NSRange(location: 0, length: runs.length),
                documentAttributes: [.documentType: NSAttributedString.DocumentType.rtf])
        }

        private init(data: Data) throws {
            let runs = try NSAttributedString(
                data: data, options: [.documentType: NSAttributedString.DocumentType.rtf], documentAttributes: nil)
            text = restoredAttributes(runs)
            richText = data
        }

        public static var transferRepresentation: some TransferRepresentation {
            DataRepresentation<Self>(contentType: .rtf) { value in
                guard let data = value.richText else { throw CocoaError(.fileWriteUnknown) }
                return data
            } importing: { data in
                try Self(data: data)
            }
            ProxyRepresentation(exporting: { (value: Self) in String(value.text.characters) })
        }
    }
}

extension AttributedString {
    public init(transferable: AttributedTextFormatting.Transferable, in environment: EnvironmentValues) throws {
        self = transferable.text
        environment.attributedTextDefinition?(&self)
    }
}

private func restoredAttributes(_ string: NSAttributedString) -> AttributedString {
    typealias Keys = AttributeScopes.SwiftUIAttributes
    var result = AttributedString()
    string.enumerateAttributes(in: NSRange(location: 0, length: string.length)) { source, range, _ in
        var attributes = AttributeContainer()
        if let font = source[.font] as? UIFont { attributes[Keys.FontAttribute.self] = Font.fixedPlatformFont(font) }
        if let color = source[.foregroundColor] as? UIColor {
            attributes[Keys.ForegroundColorAttribute.self] = Color(uiColor: color)
        }
        if let color = source[.backgroundColor] as? UIColor {
            attributes[Keys.BackgroundColorAttribute.self] = Color(uiColor: color)
        }
        if let kern = source[.kern] as? NSNumber { attributes[Keys.KerningAttribute.self] = CGFloat(kern.doubleValue) }
        if let baseline = source[.baselineOffset] as? NSNumber {
            attributes[Keys.BaselineOffsetAttribute.self] = CGFloat(baseline.doubleValue)
        }
        if let underline = source[.underlineStyle] as? Int {
            attributes[Keys.UnderlineStyleAttribute.self] = Text.LineStyle(
                nsUnderlineStyle: NSUnderlineStyle(rawValue: underline))
        }
        if let strike = source[.strikethroughStyle] as? Int {
            attributes[Keys.StrikethroughStyleAttribute.self] = Text.LineStyle(
                nsUnderlineStyle: NSUnderlineStyle(rawValue: strike))
        }
        if let link = source[.link] as? URL { attributes.link = link }
        result += AttributedString((string.string as NSString).substring(with: range), attributes: attributes)
    }
    return result
}

extension Image: Transferable {
    public static var transferRepresentation: some TransferRepresentation {
        DataRepresentation<Self>(exportedContentType: .png) { image in
            guard let data = image.resolved(EnvironmentValues())?.pngData() else {
                throw CocoaError(.fileWriteUnknown)
            }
            return data
        }
    }
}

private extension Font {
    static func fixedPlatformFont(_ font: UIFont) -> Font {
        .custom(font.fontName, fixedSize: font.pointSize)
    }
}
