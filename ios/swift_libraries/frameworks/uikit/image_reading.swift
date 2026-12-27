// Reads pictures from files and bytes, and makes variable symbols and file thumbnails.
//
// Used by code that loads pictures away from the main thread or asks for a part-filled symbol.
// Uses UIImage's own loading and preparing calls.
//
// Main parts, in order: the reader's settings, the reader, variable symbols, and file thumbnails.

import Foundation
import CoreGraphics

public struct UIImageReader {
    public struct Configuration: Equatable {
        public var prefersHighDynamicRange: Bool
        public var preparesImagesForDisplay: Bool
        public var preferredThumbnailSize: CGSize
        public var pixelsPerInch: Double

        public init() {
            prefersHighDynamicRange = false
            preparesImagesForDisplay = false
            preferredThumbnailSize = .zero
            pixelsPerInch = 0
        }
    }

    public static let `default` = UIImageReader(configuration: UIImageReader.Configuration())

    public init(configuration: UIImageReader.Configuration) { self.configuration = configuration }

    public private(set) var configuration: UIImageReader.Configuration

    public func image(contentsOf fileURL: URL) -> UIImage? {
        guard fileURL.isFileURL, let data = try? Data(contentsOf: fileURL) else { return nil }
        return image(data: data)
    }

    public func image(data: Data) -> UIImage? {
        // A point is a 163rd of an inch on an iPhone's screen at one pixel a point.
        let scale = configuration.pixelsPerInch > 0 ? CGFloat(configuration.pixelsPerInch / 163) : 1
        guard var picture = UIImage(data: data, scale: scale) else { return nil }
        let wanted = configuration.preferredThumbnailSize
        if wanted.width > 0 && wanted.height > 0 && picture.size.width > 0 && picture.size.height > 0 {
            let shrink = min(wanted.width / picture.size.width, wanted.height / picture.size.height, 1)
            let size = CGSize(width: picture.size.width * shrink, height: picture.size.height * shrink)
            picture = picture.preparingThumbnail(of: size) ?? picture
        }
        if configuration.preparesImagesForDisplay { picture = picture.preparingForDisplay() ?? picture }
        return picture
    }

    public func image(contentsOf fileURL: URL) async -> UIImage? {
        let read: () -> UIImage? = { self.image(contentsOf: fileURL) }
        return read()
    }

    public func image(data: Data) async -> UIImage? {
        let read: () -> UIImage? = { self.image(data: data) }
        return read()
    }
}

extension UIImage {
    public convenience init?(
        systemName name: String, variableValue: Double, configuration: UIImage.Configuration? = nil
    ) {
        self.init(__systemName: name, variableValue: variableValue, with: configuration)
    }

    public convenience init?(
        named name: String, in bundle: Bundle? = nil, variableValue: Double,
        configuration: UIImage.Configuration? = nil
    ) {
        self.init(__named: name, in: bundle, variableValue: variableValue, with: configuration)
    }
}

extension URLResourceValues {
    public var thumbnailDictionary: [URLThumbnailDictionaryItem: UIImage]? {
        allValues[.thumbnailDictionaryKey] as? [URLThumbnailDictionaryItem: UIImage]
    }
}
