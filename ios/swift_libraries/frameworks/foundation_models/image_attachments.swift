// Pictures attached to prompts.
//
// Used by apps that show a model a picture.
// Uses transcript image attachments.
//
// Main parts, in order: the initializers of an attachment holding a picture.

import CoreGraphics
import CoreImage
import CoreVideo
import Foundation
import ImageIO

extension Attachment where Content == ImageAttachmentContent {
    public init(_ cgImage: CGImage, orientation: CGImagePropertyOrientation? = nil) {
        self.init(piece: .image(Transcript.ImageAttachment(cgImage, orientation: orientation)), title: nil)
    }

    public init(_ ciImage: CIImage, orientation: CGImagePropertyOrientation? = nil) {
        self.init(piece: .image(Transcript.ImageAttachment(ciImage, orientation: orientation)), title: nil)
    }

    public init(_ pixelBuffer: CVPixelBuffer, orientation: CGImagePropertyOrientation? = nil) {
        self.init(piece: .image(Transcript.ImageAttachment(pixelBuffer, orientation: orientation)), title: nil)
    }

    public init(imageURL: URL, orientation: CGImagePropertyOrientation? = nil) {
        self.init(piece: .image(Transcript.ImageAttachment(imageURL: imageURL, orientation: orientation)), title: nil)
    }
}
