// Making a shared album and posting to one.
//
// Used by games that share screenshots to an album.
// Uses the system's shared album screens.
//
// Main parts, in order: the creation settings and result, then the two screens' initializers.

import Foundation
import UIKit

public struct PHSharedAlbumCreationConfiguration: Equatable, Hashable {
    public let photoLibrary: PHPhotoLibrary
    public var defaultTitle: String?
    public var defaultPolicy: PHSharedAlbumCreationSharingPolicy

    public init(photoLibrary: PHPhotoLibrary) {
        self.photoLibrary = photoLibrary
        defaultTitle = nil
        defaultPolicy = PHSharedAlbumCreationSharingPolicy(rawValue: 0)!
    }
}

public struct PHSharedAlbumCreationResult: Equatable, Hashable, Sendable {
    private let identifier: String?
    private let address: URL?
    private let failure: NSError?

    init(albumIdentifier: String?, albumURL: URL?, error: NSError?) {
        identifier = albumIdentifier
        address = albumURL
        failure = error
    }

    public var albumIdentifier: String? {
        identifier
    }

    public var albumURL: URL? {
        address
    }

    public var error: (any Error)? {
        failure
    }
}

extension PHSharedAlbumCreationViewController {
    @MainActor @preconcurrency public convenience init(configuration: PHSharedAlbumCreationConfiguration) {
        let object = __PHSharedAlbumCreationConfiguration(photoLibrary: configuration.photoLibrary)
        object.defaultTitle = configuration.defaultTitle
        object.defaultPolicy = configuration.defaultPolicy
        self.init(__configuration: object)
    }
}

extension PHSharedAlbumPostingViewController {
    @MainActor @preconcurrency public convenience init(
        items: [PHPickerResult], defaultAlbumIdentifier: String?, photoLibrary: PHPhotoLibrary
    ) {
        self.init(
            __items: items.map(\.object), defaultAlbumIdentifier: defaultAlbumIdentifier, photoLibrary: photoLibrary)
    }
}
