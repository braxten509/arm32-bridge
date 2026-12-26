// `UTType`: one kind of file, such as "PNG picture", as a Swift value.
//
// Used by games, and by our CoreTransferable, CoreText and SwiftUI.
// Uses the Objective-C class of the same name, which does the work.
//
// Main parts, in order: making one, its facts, how kinds relate, tags, kinds a game brings itself,
// sameness, words, crossing to Objective-C, and saving.

import Foundation
@_exported import UniformTypeIdentifiers

public struct UTType: @unchecked Sendable {
    let reference: UTTypeReference

    init(_ reference: UTTypeReference) { self.reference = reference }
}

extension UTType {
    public init?(_ identifier: String) {
        guard let found = UTTypeReference(identifier) else { return nil }
        self.init(found)
    }

    public init?(identifier: String, allowUndeclared: Bool) {
        let made = allowUndeclared ? UTTypeReference(exportedAs: identifier) : nil
        guard let found = UTTypeReference(identifier) ?? made else { return nil }
        self.init(found)
    }

    public init?(filenameExtension: String, conformingTo supertype: UTType = .data) {
        self.init(tag: filenameExtension, tagClass: .filenameExtension, conformingTo: supertype)
    }

    public init?(mimeType: String, conformingTo supertype: UTType = .data) {
        self.init(tag: mimeType, tagClass: .mimeType, conformingTo: supertype)
    }

    public var identifier: String { reference.identifier }
    public var preferredFilenameExtension: String? { reference.preferredFilenameExtension }
    public var preferredMIMEType: String? { reference.preferredMIMEType }
    public var localizedDescription: String? { reference.localizedDescription }
    public var version: Int? { reference.version?.intValue }
    public var referenceURL: URL? { reference.referenceURL }
    public var isDynamic: Bool { reference.isDynamic }
    public var isDeclared: Bool { reference.isDeclared }
    public var isPublic: Bool { reference.isPublic }
}

extension UTType {
    public func conforms(to type: UTType) -> Bool { reference.conforms(to: type) }
    public func isSupertype(of type: UTType) -> Bool { reference.isSupertype(of: type) }
    public func isSubtype(of type: UTType) -> Bool { reference.isSubtype(of: type) }
    public var supertypes: Set<UTType> { reference.supertypes }
}

extension UTType {
    public init?(tag: String, tagClass: UTTagClass, conformingTo supertype: UTType?) {
        let found = UTTypeReference(tag: tag, tagClass: tagClass.rawValue, conformingTo: supertype)
        guard let found else { return nil }
        self.init(found)
    }

    public static func types(tag: String, tagClass: UTTagClass, conformingTo supertype: UTType?) -> [UTType] {
        UTTypeReference.types(tag: tag, tagClass: tagClass.rawValue, conformingTo: supertype)
    }

    public var tags: [UTTagClass: [String]] {
        let pairs = reference.tags.map { (UTTagClass(rawValue: $0.key), $0.value) }
        return Dictionary(uniqueKeysWithValues: pairs)
    }
}

extension UTType {
    public init(exportedAs identifier: String, conformingTo parentType: UTType? = nil) {
        if let parentType {
            self.init(UTTypeReference(exportedAs: identifier, conformingTo: parentType))
        } else {
            self.init(UTTypeReference(exportedAs: identifier))
        }
    }

    public init(importedAs identifier: String, conformingTo parentType: UTType? = nil) {
        if let parentType {
            self.init(UTTypeReference(importedAs: identifier, conformingTo: parentType))
        } else {
            self.init(UTTypeReference(importedAs: identifier))
        }
    }
}

extension UTType: Equatable, Hashable {
    public static func == (lhs: UTType, rhs: UTType) -> Bool { lhs.reference.isEqual(rhs.reference) }
    public func hash(into hasher: inout Hasher) { hasher.combine(reference) }
}

extension UTType: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { identifier }
    public var debugDescription: String { reference.debugDescription }
}

extension UTType: ReferenceConvertible {
    public typealias ReferenceType = UTTypeReference

    public func _bridgeToObjectiveC() -> UTTypeReference { reference }

    public static func _forceBridgeFromObjectiveC(_ source: UTTypeReference, result: inout UTType?) {
        result = UTType(source)
    }

    public static func _conditionallyBridgeFromObjectiveC(
        _ source: UTTypeReference, result: inout UTType?
    ) -> Bool {
        result = UTType(source)
        return true
    }

    public static func _unconditionallyBridgeFromObjectiveC(_ source: UTTypeReference?) -> UTType {
        UTType(source!)
    }
}

extension UTType: Codable {
    private enum CodingKeys: String, CodingKey { case identifier }

    /// Kinds Apple names itself are saved under a key, all others as plain text; both can be read.
    public func encode(to encoder: any Encoder) throws {
        if isPublic {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encode(identifier, forKey: .identifier)
        } else {
            var container = encoder.singleValueContainer()
            try container.encode(identifier)
        }
    }

    public init(from decoder: any Decoder) throws {
        let identifier: String
        if let text = try? decoder.singleValueContainer().decode(String.self) {
            identifier = text
        } else {
            identifier = try decoder.container(keyedBy: CodingKeys.self).decode(String.self, forKey: .identifier)
        }
        guard let found = UTTypeReference(identifier) else {
            let facts = [NSDebugDescriptionErrorKey: "Unrecognized type identifier.", "UTIdentifier": identifier]
            throw NSError(domain: NSCocoaErrorDomain, code: CocoaError.coderReadCorrupt.rawValue, userInfo: facts)
        }
        self.init(found)
    }
}
