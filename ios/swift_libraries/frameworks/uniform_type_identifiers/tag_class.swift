// `UTTagClass`: what kind of name a tag is, such as a file ending or a MIME name.
//
// Used by `UTType`.
// Uses the constants of Game Bridge's own type list.
//
// Main parts, in order: the value, the two known classes, words, and saving.

import Foundation
@_exported import UniformTypeIdentifiers

public struct UTTagClass: RawRepresentable, Sendable {
    public let rawValue: String

    public init(rawValue: String) { self.rawValue = rawValue }
}

extension UTTagClass {
    public static var filenameExtension: UTTagClass { UTTagClass(rawValue: __UTTagClassFilenameExtension) }
    public static var mimeType: UTTagClass { UTTagClass(rawValue: __UTTagClassMIMEType) }
}

extension UTTagClass: Equatable, Hashable {
    public static func == (lhs: UTTagClass, rhs: UTTagClass) -> Bool { lhs.rawValue == rhs.rawValue }
    public func hash(into hasher: inout Hasher) { hasher.combine(rawValue) }
}

extension UTTagClass: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { rawValue }
    public var debugDescription: String { rawValue }
}

extension UTTagClass: Codable {
    public func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(rawValue)
    }

    public init(from decoder: any Decoder) throws {
        self.init(rawValue: try decoder.singleValueContainer().decode(String.self))
    }
}
