// What the photo picker of SwiftUI hands back, and the settings of the picker.
//
// Used by programs that import both PhotosUI and SwiftUI. Apple keeps it in a library of its own,
// `_PhotosUI_SwiftUI`, and so do we. Uses the picker's results and item providers.
//
// Main parts, in order: the selection behavior and style, a picked item, loading it, and live photos.

@_exported import PhotosUI
import CoreTransferable
import Foundation
import Photos
import SwiftUI
import UniformTypeIdentifiers

public struct PhotosPickerSelectionBehavior: Equatable, Hashable, Sendable {
    let number: Int
    public static let `default` = PhotosPickerSelectionBehavior(number: 0)
    public static let ordered = PhotosPickerSelectionBehavior(number: 1)
    public static let continuous = PhotosPickerSelectionBehavior(number: 2)
    public static let continuousAndOrdered = PhotosPickerSelectionBehavior(number: 3)
}

public struct PhotosPickerStyle: Equatable, Hashable, Sendable {
    let number: Int
    public static let presentation = PhotosPickerStyle(number: 0)
    public static let inline = PhotosPickerStyle(number: 1)
    public static let compact = PhotosPickerStyle(number: 2)
}

public struct PhotosPickerItem: Equatable, Hashable, @unchecked Sendable {
    public struct EncodingDisambiguationPolicy: Equatable, Hashable, Sendable {
        let number: Int
        public static let automatic = EncodingDisambiguationPolicy(number: 0)
        public static let current = EncodingDisambiguationPolicy(number: 1)
        public static let compatible = EncodingDisambiguationPolicy(number: 2)
    }

    private let identifier: String?
    let result: PHPickerResult?

    public var itemIdentifier: String? { return identifier }

    public var supportedContentTypes: [UTType] {
        return result?.itemProvider.registeredTypeIdentifiers.compactMap { UTType($0) } ?? []
    }

    public init(itemIdentifier: String) {
        identifier = itemIdentifier
        result = nil
    }

    init(_ result: PHPickerResult) {
        identifier = result.assetIdentifier
        self.result = result
    }

    @discardableResult
    @preconcurrency public func loadTransferable<T: Transferable>(
        type: T.Type, completionHandler: @escaping @Sendable (Result<T?, any Error>) -> Void
    ) -> Progress {
        guard let provider = result?.itemProvider else {
            DispatchQueue.global().async { completionHandler(.success(nil)) }
            return Progress(totalUnitCount: 1)
        }
        return provider.loadTransferable(type: type) { loaded in
            switch loaded {
            case .success(let value): completionHandler(.success(value))
            case .failure(let error): completionHandler(.failure(error))
            }
        }
    }

    public func loadTransferable<T: Transferable>(type: T.Type) async throws -> sending T? {
        return try await withCheckedThrowingContinuation { continuation in
            loadTransferable(type: type) { continuation.resume(with: $0) }
        }
    }

    public func requestThumbnailImageURL(
        preferredSize: PHPickerThumbnailSize, resultHandler: @escaping (Result<URL, any Error>) -> Void
    ) {
        guard let result else {
            resultHandler(.failure(NSError(domain: "PHPhotosErrorDomain", code: 3311)))
            return
        }
        result.requestThumbnailImageURL(preferredSize: preferredSize, resultHandler: resultHandler)
    }

    public static func == (a: PhotosPickerItem, b: PhotosPickerItem) -> Bool {
        return a.identifier == b.identifier && a.result == b.result
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(identifier)
        hasher.combine(result)
    }
}

/// No photo of this phone moves, so a live photo can't be made from what was picked.
extension PHLivePhoto: @retroactive Transferable {
    public static var transferRepresentation: some TransferRepresentation {
        DataRepresentation<PHLivePhoto>(importedContentType: UTType("com.apple.live-photo") ?? .data) { _ in
            throw CocoaError(.featureUnsupported)
        }
    }
}
