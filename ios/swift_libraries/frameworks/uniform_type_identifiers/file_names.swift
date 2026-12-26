// File addresses that get the right ending for a kind of file, and the kind of a file at an address.
//
// Used by games and by our CoreTransferable.
// Uses `NSURL`'s own calls for the endings.
//
// Main parts, in order: a file's kind, adding a name, adding an ending, and the calls text may not have.

import Foundation
@_exported import UniformTypeIdentifiers

extension URLResourceValues {
    public var contentType: UTType? { (allValues[.contentTypeKey] as? UTTypeReference).map(UTType.init) }
}

extension URL {
    public func appendingPathComponent(_ partialName: String, conformingTo contentType: UTType) -> URL {
        (self as NSURL).appendingPathComponent(partialName, conformingTo: contentType)
    }

    public mutating func appendPathComponent(_ partialName: String, conformingTo contentType: UTType) {
        self = appendingPathComponent(partialName, conformingTo: contentType)
    }

    public func appendingPathExtension(for contentType: UTType) -> URL {
        (self as NSURL).appendingPathExtension(for: contentType)
    }

    public mutating func appendPathExtension(for contentType: UTType) {
        self = appendingPathExtension(for: contentType)
    }
}

extension String {
    @available(*, unavailable, message: "Use appendingPathExtension(for:) on URL instead.")
    public func appendingPathExtension(for contentType: UTType) -> Never { fatalError() }

    @available(*, unavailable, message: "Use appendingPathComponent(_:conformingTo:) on URL instead.")
    public func appendingPathComponent(_ partialName: String, conformingTo contentType: UTType) -> Never {
        fatalError()
    }
}
