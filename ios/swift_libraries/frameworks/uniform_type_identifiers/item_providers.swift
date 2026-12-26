// Handing files and data from one place to another, by kind of file.
//
// Used by games and by our CoreTransferable.
// Uses `NSItemProvider`, which does the work.
//
// Main parts, in order: a provider for a file, offering data and files, and asking for them.

import Foundation
@_exported import UniformTypeIdentifiers

extension NSItemProvider {
    public convenience init(
        contentsOf fileURL: URL, contentType: UTType?, openInPlace: Bool = false, coordinated: Bool = false,
        visibility: NSItemProviderRepresentationVisibility = .all
    ) {
        self.init(
            __contentsOf: fileURL, contentType: contentType, openInPlace: openInPlace, coordinated: coordinated,
            visibility: visibility)
    }

    public func registerDataRepresentation(
        for contentType: UTType, visibility: NSItemProviderRepresentationVisibility = .all,
        loadHandler: @escaping @Sendable (@escaping (Data?, (any Error)?) -> Void) -> Progress?
    ) {
        __registerDataRepresentation(forContentType: contentType, visibility: visibility, loadHandler: loadHandler)
    }

    public func registerFileRepresentation(
        for contentType: UTType, visibility: NSItemProviderRepresentationVisibility = .all, openInPlace: Bool = false,
        loadHandler: @escaping @Sendable (@escaping (URL?, Bool, (any Error)?) -> Void) -> Progress?
    ) {
        __registerFileRepresentation(
            forContentType: contentType, visibility: visibility, openInPlace: openInPlace, loadHandler: loadHandler)
    }

    public func loadDataRepresentation(
        for contentType: UTType, completionHandler: @escaping @Sendable (Data?, (any Error)?) -> Void
    ) -> Progress {
        __loadDataRepresentation(forContentType: contentType, completionHandler: completionHandler)
    }

    public func loadFileRepresentation(
        for contentType: UTType, openInPlace: Bool = false,
        completionHandler: @escaping @Sendable (URL?, Bool, (any Error)?) -> Void
    ) -> Progress {
        __loadFileRepresentation(
            forContentType: contentType, openInPlace: openInPlace, completionHandler: completionHandler)
    }
}
