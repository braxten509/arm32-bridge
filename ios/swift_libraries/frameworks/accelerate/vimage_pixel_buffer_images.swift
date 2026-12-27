// Pixel buffers made from CoreGraphics images and video frames, and turned back into them.
//
// Used by games that load art or camera frames and then work on the pixels.
// Uses the pixel buffers and the C vImage image calls.
//
// Main parts, in order: images in, images out, frames in, frames out, frames that share a buffer.

import CoreGraphics
import CoreVideo
import Darwin

// Lets vImage allocate and fill a buffer, then owns what it made.
private func decoded(
  _ image: CGImage, format: inout vImage_CGImageFormat
) throws -> (buffer: vImage_Buffer, owner: PixelMemory) {
  var buffer = vImage_Buffer()
  try checkImageError(vImageBuffer_InitWithCGImage(&buffer, &format, nil, image, 0))
  let data = pixelData(buffer)
  return (buffer, PixelMemory { Darwin.free(data) })
}

extension vImage.PixelBuffer where Format == vImage.DynamicPixelFormat {
  public static func makeDynamicPixelBufferAndCGImageFormat(
    cgImage: CGImage
  ) throws -> (pixelBuffer: vImage.PixelBuffer<vImage.DynamicPixelFormat>, cgImageFormat: vImage_CGImageFormat) {
    guard var format = vImage_CGImageFormat(cgImage: cgImage) else { throw vImage.Error.invalidImageFormat }
    let result = try decoded(cgImage, format: &format)
    return (vImage.PixelBuffer<vImage.DynamicPixelFormat>(planes: [result.buffer], owners: [result.owner]), format)
  }

  public func makeArray<U>(of scalarType: U.Type, channelCount: Int) -> [U] {
    let perRow = width * channelCount
    let total = perRow * height
    return [U](unsafeUninitializedCapacity: total) { values, count in
      copyRows(
        from: pixelData(planes[0]), rowBytes: planes[0].rowBytes,
        to: UnsafeMutableRawPointer(values.baseAddress!), rowBytes: perRow * MemoryLayout<U>.stride,
        bytesPerRow: perRow * MemoryLayout<U>.stride, height: height)
      count = total
    }
  }
}

// The image layout that matches a pixel format, keeping the image's colors where it can.
private func imageFormat(
  for image: CGImage, bitsPerComponent: Int, bitsPerPixel: Int
) -> vImage_CGImageFormat? {
  let channels = bitsPerPixel / bitsPerComponent
  let wanted: CGColorSpaceModel = channels < 3 ? .monochrome : .rgb
  var space = image.colorSpace
  if space?.model != wanted {
    space = wanted == .monochrome ? CGColorSpaceCreateDeviceGray() : CGColorSpaceCreateDeviceRGB()
  }
  var info: UInt32 = CGImageAlphaInfo.none.rawValue
  if channels == 2 || channels == 4 {
    let alpha = image.alphaInfo
    let hasAlpha = alpha != .none && alpha != .noneSkipFirst && alpha != .noneSkipLast
    info = (hasAlpha ? CGImageAlphaInfo.first : CGImageAlphaInfo.noneSkipFirst).rawValue
  }
  if bitsPerComponent == 32 {
    info |= CGBitmapInfo.floatComponents.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
  } else if bitsPerComponent == 16 {
    info |= CGBitmapInfo.byteOrder16Little.rawValue
  }
  guard let colorSpace = space else { return nil }
  return vImage_CGImageFormat(
    bitsPerComponent: bitsPerComponent, bitsPerPixel: bitsPerPixel, colorSpace: colorSpace,
    bitmapInfo: CGBitmapInfo(rawValue: info))
}

extension vImage.PixelBuffer where Format: InitializableFromCGImage, Format: StaticPixelFormat {
  public static func makePixelBufferAndCGImageFormat(
    cgImage: CGImage, pixelFormat: Format.Type = Format.self
  ) throws -> (pixelBuffer: vImage.PixelBuffer<Format>, cgImageFormat: vImage_CGImageFormat) {
    guard var format = imageFormat(
      for: cgImage, bitsPerComponent: Format.bitCountPerComponent, bitsPerPixel: Format.bitCountPerPixel)
    else { throw vImage.Error.invalidImageFormat }
    if Format.ComponentType.self == Pixel_16F.self && Format.bitCountPerComponent == 16 {
      format.bitmapInfo = CGBitmapInfo(rawValue: format.bitmapInfo.rawValue | CGBitmapInfo.floatComponents.rawValue)
    }
    let result = try decoded(cgImage, format: &format)
    return (vImage.PixelBuffer<Format>(planes: [result.buffer], owners: [result.owner]), format)
  }

  public init(
    cgImage: CGImage, cgImageFormat: inout vImage_CGImageFormat, pixelFormat: Format.Type = Format.self
  ) throws {
    if cgImageFormat.bitsPerPixel == 0 {
      cgImageFormat = try Self.makePixelBufferAndCGImageFormat(cgImage: cgImage).cgImageFormat
    }
    precondition(Int(cgImageFormat.bitsPerPixel) == Format.bitCountPerPixel, "The format does not match the pixels.")
    let result = try decoded(cgImage, format: &cgImageFormat)
    self.init(planes: [result.buffer], owners: [result.owner])
  }
}

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  public func makeCGImage(cgImageFormat: vImage_CGImageFormat) -> CGImage? {
    return try? withExtendedLifetime(owners) {
      try planes[0].createCGImage(format: cgImageFormat)
    }
  }
}

extension vImage.PixelBuffer where Format: SinglePlanePixelFormat {
  public init(
    referencing lockedCVPixelBuffer: CVPixelBuffer, planeIndex: Int, overrideSize: vImage.Size? = nil,
    pixelFormat: Format.Type = Format.self
  ) {
    let frame = lockedCVPixelBuffer
    let planar = CVPixelBufferGetPlaneCount(frame) > 0
    let data = planar ? CVPixelBufferGetBaseAddressOfPlane(frame, planeIndex) : CVPixelBufferGetBaseAddress(frame)
    let width = planar ? CVPixelBufferGetWidthOfPlane(frame, planeIndex) : CVPixelBufferGetWidth(frame)
    let height = planar ? CVPixelBufferGetHeightOfPlane(frame, planeIndex) : CVPixelBufferGetHeight(frame)
    let rowBytes = planar
      ? CVPixelBufferGetBytesPerRowOfPlane(frame, planeIndex) : CVPixelBufferGetBytesPerRow(frame)
    let buffer = vImage_Buffer(
      data: data!, height: vImagePixelCount(overrideSize?.height ?? height),
      width: vImagePixelCount(overrideSize?.width ?? width), rowBytes: rowBytes)
    self.init(planes: [buffer], owners: [PixelMemory { withExtendedLifetime(frame) {} }])
  }

  public init(
    copying cvPixelBuffer: CVPixelBuffer, cvImageFormat: vImageCVImageFormat,
    cgImageFormat: inout vImage_CGImageFormat, pixelFormat: Format.Type = Format.self
  ) throws {
    var buffer = vImage_Buffer()
    CVPixelBufferLockBaseAddress(cvPixelBuffer, .readOnly)
    defer { CVPixelBufferUnlockBaseAddress(cvPixelBuffer, .readOnly) }
    try checkImageError(vImageBuffer_InitWithCVPixelBuffer(
      &buffer, &cgImageFormat, cvPixelBuffer, cvImageFormat, nil, 0))
    let data = pixelData(buffer)
    self.init(planes: [buffer], owners: [PixelMemory { Darwin.free(data) }])
  }

  public init(
    referencing lockedCVPixelBuffer: CVPixelBuffer, converter: vImageConverter,
    destinationPixelFormat: Format.Type = Format.self
  ) {
    let frame = lockedCVPixelBuffer
    var buffers = [vImage_Buffer](repeating: vImage_Buffer(), count: max(converter.sourceBufferCount, 1))
    let status = buffers.withUnsafeMutableBufferPointer { pointers in
      vImageBuffer_InitForCopyFromCVPixelBuffer(pointers.baseAddress!, converter, frame, 0)
    }
    precondition(status == 0, "The frame does not fit the converter.")
    self.init(planes: [buffers[0]], owners: [PixelMemory { withExtendedLifetime(frame) {} }])
  }

  public func copy(
    to cvPixelBuffer: CVPixelBuffer, cvImageFormat: vImageCVImageFormat, cgImageFormat: vImage_CGImageFormat
  ) throws {
    var buffer = planes[0]
    var format = cgImageFormat
    CVPixelBufferLockBaseAddress(cvPixelBuffer, [])
    defer { CVPixelBufferUnlockBaseAddress(cvPixelBuffer, []) }
    try withExtendedLifetime(owners) {
      try checkImageError(vImageBuffer_CopyToCVPixelBuffer(
        &buffer, &format, cvPixelBuffer, cvImageFormat, nil, 0))
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func withCVPixelBuffer(readOnly: Bool, body: (CVPixelBuffer) -> Void) {
    var frame: CVPixelBuffer?
    let status = CVPixelBufferCreateWithBytes(
      nil, width, height, kCVPixelFormatType_32ARGB, pixelData(planes[0]), planes[0].rowBytes,
      nil, nil, nil, &frame)
    guard status == kCVReturnSuccess, let made = frame else { return }
    let flags: CVPixelBufferLockFlags = readOnly ? .readOnly : []
    CVPixelBufferLockBaseAddress(made, flags)
    withExtendedLifetime(owners) { body(made) }
    CVPixelBufferUnlockBaseAddress(made, flags)
  }
}
