// The reference picture viewer and the sheets of shared albums.
//
// Used by programs that show a picture for comparison or post to a shared album.
// Uses SwiftUI's sheets and alerts; this phone has no shared albums, so those say so and fail.
//
// Main parts, in order: the viewer, its modifiers, the sheet that says no, and the album modifiers.

import Foundation
import Photos
import SwiftUI
import UIKit

/// A picture over the whole screen; closing it empties the binding and tells the program.
private struct PictureViewer<Value>: ViewModifier {
    let value: Binding<Value?>
    let adjusted: CGImage?
    let picture: (Value, @escaping (UIImage?) -> Void) -> Void
    let done: (Value) -> Void
    @State private var shown: UIImage?
    @State private var last: Value?

    func body(content: Content) -> some View {
        content.sheet(
            isPresented: Binding(get: { value.wrappedValue != nil }, set: { if !$0 { value.wrappedValue = nil } }),
            onDismiss: {
                if let last { done(last) }
                (last, shown) = (nil, nil)
            }
        ) {
            ZStack {
                Color.black.ignoresSafeArea()
                if let adjusted {
                    Image(uiImage: UIImage(cgImage: adjusted)).resizable().scaledToFit()
                } else if let shown {
                    Image(uiImage: shown).resizable().scaledToFit()
                } else {
                    ProgressView()
                }
            }
            .onAppear {
                guard let asked = value.wrappedValue else { return }
                last = asked
                picture(asked) { image in DispatchQueue.main.async { shown = image } }
            }
        }
    }
}

private func picture(of asset: PHAsset, _ give: @escaping (UIImage?) -> Void) {
    PHImageManager.default().requestImage(
        for: asset, targetSize: PHImageManagerMaximumSize, contentMode: .aspectFit, options: nil
    ) { image, _ in give(image) }
}

private func picture(of provider: NSItemProvider?, _ give: @escaping (UIImage?) -> Void) {
    guard let provider else { return give(nil) }
    _ = provider.loadDataRepresentation(forTypeIdentifier: "public.image") { data, _ in
        give(data.flatMap { UIImage(data: $0) })
    }
}

/// Tells how a viewer of a picked item ended: with its asset, when it has one.
private func finish(_ identifier: String?, _ told: ((Result<PHAsset, any Error>) -> Void)?) {
    let found = identifier.map { PHAsset.fetchAssets(withLocalIdentifiers: [$0], options: nil) }
    if let asset = found?.firstObject {
        told?(.success(asset))
    } else {
        told?(.failure(NSError(domain: "PHPhotosErrorDomain", code: 3311)))
    }
}

extension View {
    @MainActor @preconcurrency public func photosReferenceImageViewer(
        asset: Binding<PHAsset?>, onProcessingCompletion: ((Result<PHAsset, any Error>) -> Void)?
    ) -> some View {
        return photosReferenceImageViewer(
            asset: asset, adjustedImage: nil, onProcessingCompletion: onProcessingCompletion)
    }

    @MainActor @preconcurrency public func photosReferenceImageViewer(
        pickerItem: Binding<PhotosPickerItem?>, onProcessingCompletion: ((Result<PHAsset, any Error>) -> Void)?
    ) -> some View {
        return photosReferenceImageViewer(
            pickerItem: pickerItem, adjustedImage: nil, onProcessingCompletion: onProcessingCompletion)
    }

    @MainActor @preconcurrency public func photosReferenceImageViewer(
        pickerResult: Binding<PHPickerResult?>, onProcessingCompletion: ((Result<PHAsset, any Error>) -> Void)?
    ) -> some View {
        return photosReferenceImageViewer(
            pickerResult: pickerResult, adjustedImage: nil, onProcessingCompletion: onProcessingCompletion)
    }

    @MainActor @preconcurrency public func photosReferenceImageViewer(
        fileURL: Binding<URL?>, onProcessingCompletion: ((Result<URL, any Error>) -> Void)?
    ) -> some View {
        return photosReferenceImageViewer(
            fileURL: fileURL, adjustedImage: nil, onProcessingCompletion: onProcessingCompletion)
    }

    @MainActor @preconcurrency public func photosReferenceImageViewer(
        asset: Binding<PHAsset?>, adjustedImage: CGImage?,
        onProcessingCompletion: ((Result<PHAsset, any Error>) -> Void)?
    ) -> some View {
        return modifier(PictureViewer(
            value: asset, adjusted: adjustedImage, picture: { picture(of: $0, $1) },
            done: { onProcessingCompletion?(.success($0)) }))
    }

    @MainActor @preconcurrency public func photosReferenceImageViewer(
        pickerItem: Binding<PhotosPickerItem?>, adjustedImage: CGImage?,
        onProcessingCompletion: ((Result<PHAsset, any Error>) -> Void)?
    ) -> some View {
        return modifier(PictureViewer(
            value: pickerItem, adjusted: adjustedImage,
            picture: { picture(of: $0.result?.itemProvider, $1) },
            done: { finish($0.itemIdentifier, onProcessingCompletion) }))
    }

    @MainActor @preconcurrency public func photosReferenceImageViewer(
        pickerResult: Binding<PHPickerResult?>, adjustedImage: CGImage?,
        onProcessingCompletion: ((Result<PHAsset, any Error>) -> Void)?
    ) -> some View {
        return modifier(PictureViewer(
            value: pickerResult, adjusted: adjustedImage, picture: { picture(of: $0.itemProvider, $1) },
            done: { finish($0.assetIdentifier, onProcessingCompletion) }))
    }

    @MainActor @preconcurrency public func photosReferenceImageViewer(
        fileURL: Binding<URL?>, adjustedImage: CGImage?,
        onProcessingCompletion: ((Result<URL, any Error>) -> Void)?
    ) -> some View {
        return modifier(PictureViewer(
            value: fileURL, adjusted: adjustedImage,
            picture: { url, give in give(UIImage(contentsOfFile: url.path)) },
            done: { onProcessingCompletion?(.success($0)) }))
    }
}

/// Says that there are no shared albums, then calls `closed`.
private struct NoAlbumSheet: ViewModifier {
    @Binding var isPresented: Bool
    let closed: () -> Void

    func body(content: Content) -> some View {
        content
            .alert("Shared Albums", isPresented: $isPresented) {
                Button("OK", role: .cancel) {}
            } message: {
                Text("Shared albums aren’t available here.")
            }
            .onChange(of: isPresented) { wasShown, isShown in
                if wasShown && !isShown { closed() }
            }
    }
}

private var noSharedAlbums: NSError { return NSError(domain: "PHPhotosErrorDomain", code: 3300) }

extension View {
    nonisolated public func photosSharedAlbumCreationSheet(
        isPresented: Binding<Bool>, defaultTitle: String? = nil,
        defaultSharingPolicy: PHSharedAlbumCreationSharingPolicy? = nil, photoLibrary: PHPhotoLibrary,
        onCompletion: ((PHSharedAlbumCreationResult?) -> Void)? = nil
    ) -> some View {
        return modifier(NoAlbumSheet(isPresented: isPresented) { onCompletion?(nil) })
    }

    nonisolated public func photosSharedAlbumCustomizationSheet(
        isPresented: Binding<Bool>, albumIdentifier: String?, photoLibrary: PHPhotoLibrary,
        onCompletion: (((any Error)?) -> Void)? = nil
    ) -> some View {
        return modifier(NoAlbumSheet(isPresented: isPresented) { onCompletion?(noSharedAlbums) })
    }

    nonisolated public func postToPhotosSharedAlbumSheet(
        isPresented: Binding<Bool>, items: [PhotosPickerItem], photoLibrary: PHPhotoLibrary,
        defaultAlbumIdentifier: String? = nil, completion: ((Result<Void, any Error>) -> Void)? = nil
    ) -> some View {
        return modifier(NoAlbumSheet(isPresented: isPresented) { completion?(.failure(noSharedAlbums)) })
    }

    nonisolated public func postToPhotosSharedAlbumSheet(
        isPresented: Binding<Bool>, items: [PHPickerResult], photoLibrary: PHPhotoLibrary,
        defaultAlbumIdentifier: String? = nil, completion: ((Result<Void, any Error>) -> Void)? = nil
    ) -> some View {
        return modifier(NoAlbumSheet(isPresented: isPresented) { completion?(.failure(noSharedAlbums)) })
    }

    nonisolated public func photosSharedAlbumPostingSheet(
        isPresented: Binding<Bool>, items: [PhotosPickerItem], defaultAlbumIdentifier: String? = nil,
        photoLibrary: PHPhotoLibrary, completion: ((Result<String, any Error>) -> Void)? = nil
    ) -> some View {
        return modifier(NoAlbumSheet(isPresented: isPresented) { completion?(.failure(noSharedAlbums)) })
    }

    nonisolated public func photosSharedAlbumPostingSheet(
        isPresented: Binding<Bool>, items: [PHPickerResult], defaultAlbumIdentifier: String? = nil,
        photoLibrary: PHPhotoLibrary, completion: ((Result<String, any Error>) -> Void)? = nil
    ) -> some View {
        return modifier(NoAlbumSheet(isPresented: isPresented) { completion?(.failure(noSharedAlbums)) })
    }
}
