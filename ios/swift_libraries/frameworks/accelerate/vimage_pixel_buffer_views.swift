// Ways to look at a pixel buffer: as numbers in a row, as a matrix, or as a smaller window into it.
//
// Used by games that mix vImage with vDSP and matrix code, or that cut pictures apart.
// Uses the pixel buffers and the vector buffer protocols.
//
// Main parts, in order: matrix protocols, copying and cropping, vector access, arrays seen as buffers.

import CoreGraphics

@frozen public enum AccelerateMatrixOrder: Int {
  case rowMajor
  case columnMajor
}

public protocol AccelerateMatrixBuffer<Element> {
  associatedtype Element
  var rowCount: Int { get }
  var columnCount: Int { get }
  var accelerateMatrixOrder: AccelerateMatrixOrder { get }
  var leadingDimension: Int { get }
  func withUnsafeBufferPointer<R>(_ body: (UnsafeBufferPointer<Element>) throws -> R) rethrows -> R
}

public protocol AccelerateMutableMatrixBuffer<Element>: AccelerateMatrixBuffer {
  mutating func withUnsafeMutableBufferPointer<R>(
    _ body: (inout UnsafeMutableBufferPointer<Element>) throws -> R
  ) rethrows -> R
}

// Copies a rectangle of bytes between two pictures whose rows may be spaced differently.
func copyRows(
  from source: UnsafeRawPointer, rowBytes sourceRowBytes: Int,
  to destination: UnsafeMutableRawPointer, rowBytes destinationRowBytes: Int,
  bytesPerRow: Int, height: Int
) {
  for row in 0 ..< height {
    (destination + row * destinationRowBytes).copyMemory(from: source + row * sourceRowBytes, byteCount: bytesPerRow)
  }
}

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  public var channelCount: Int { return Format.channelCount }
  public var byteCountPerPixel: Int { return Format.bitCountPerPixel / 8 }

  var packedRowBytes: Int { return width * byteCountPerPixel }

  public func copy(to destinationBuffer: vImage.PixelBuffer<Format>) {
    precondition(size == destinationBuffer.size, "Source and destination buffer must be the same size.")
    copyRows(
      from: pixelData(planes[0]), rowBytes: planes[0].rowBytes, to: pixelData(destinationBuffer.planes[0]),
      rowBytes: destinationBuffer.planes[0].rowBytes, bytesPerRow: packedRowBytes, height: height)
  }

  private func window(x: Int, y: Int, width windowWidth: Int, height windowHeight: Int) -> Self {
    precondition(x >= 0 && y >= 0 && x + windowWidth <= width && y + windowHeight <= height, "Outside the picture.")
    let start = pixelData(planes[0]) + y * planes[0].rowBytes + x * byteCountPerPixel
    let buffer = vImage_Buffer(
      data: start, height: vImagePixelCount(windowHeight), width: vImagePixelCount(windowWidth),
      rowBytes: planes[0].rowBytes)
    return Self(planes: [buffer], owners: owners)
  }

  private func window(_ rect: CGRect) -> Self {
    return window(x: Int(rect.origin.x), y: Int(rect.origin.y), width: Int(rect.width), height: Int(rect.height))
  }

  public func cropped(to rect: CGRect) -> vImage.PixelBuffer<Format> {
    let part = window(rect)
    let result = vImage.PixelBuffer<Format>(width: part.width, height: part.height)
    part.copy(to: result)
    return result
  }

  public func crop(at origin: CGPoint, destination: vImage.PixelBuffer<Format>) {
    window(x: Int(origin.x), y: Int(origin.y), width: destination.width, height: destination.height)
      .copy(to: destination)
  }

  public func withUnsafeRegionOfInterest<R>(
    _ regionOfInterest: CGRect, _ body: (vImage.PixelBuffer<Format>) throws -> R
  ) rethrows -> R {
    return try body(window(regionOfInterest))
  }
}

extension vImage.PixelBuffer: AccelerateBuffer, AccelerateMutableBuffer where Format: StaticPixelFormat {
  public typealias Element = Format.ComponentType

  public var bytesPerRow: Int { return planes[0].rowBytes }
  public var rowStride: Int { return planes[0].rowBytes / MemoryLayout<Format.ComponentType>.stride }
  public var count: Int { return rowStride * height }

  public func withUnsafeBufferPointer<R>(
    _ body: (UnsafeBufferPointer<Format.ComponentType>) throws -> R
  ) rethrows -> R {
    let start = pixelData(planes[0]).bindMemory(to: Format.ComponentType.self, capacity: count)
    return try withExtendedLifetime(owners) {
      try body(UnsafeBufferPointer(start: start, count: count))
    }
  }

  public func withUnsafeMutableBufferPointer<R>(
    _ body: (inout UnsafeMutableBufferPointer<Format.ComponentType>) throws -> R
  ) rethrows -> R {
    let start = pixelData(planes[0]).bindMemory(to: Format.ComponentType.self, capacity: count)
    var buffer = UnsafeMutableBufferPointer(start: start, count: count)
    return try withExtendedLifetime(owners) { try body(&buffer) }
  }

  public init<U: AccelerateBuffer>(
    pixelValues: U, size: vImage.Size, pixelFormat: Format.Type = Format.self
  ) where Format.ComponentType == U.Element {
    self = Self.newPlanes(
      width: size.width, height: size.height, bitsPerPixel: Format.bitCountPerPixel, count: 1)
    precondition(pixelValues.count >= size.width * size.height * Format.channelCount, "Too few pixel values.")
    pixelValues.withUnsafeBufferPointer { values in
      copyRows(
        from: UnsafeRawPointer(values.baseAddress!), rowBytes: packedRowBytes, to: pixelData(planes[0]),
        rowBytes: planes[0].rowBytes, bytesPerRow: packedRowBytes, height: size.height)
    }
  }

  // The values without the padding at the end of each row.
  public var array: [Format.ComponentType] {
    let perRow = width * Format.channelCount
    return withUnsafeBufferPointer { values in
      var result: [Format.ComponentType] = []
      result.reserveCapacity(perRow * height)
      for row in 0 ..< height {
        result.append(contentsOf: values[row * rowStride ..< row * rowStride + perRow])
      }
      return result
    }
  }
}

extension vImage.PixelBuffer: AccelerateMatrixBuffer where Format: StaticPixelFormat {
  public var rowCount: Int { return height }
  public var columnCount: Int { return width * Format.channelCount }
  public var accelerateMatrixOrder: AccelerateMatrixOrder { return .rowMajor }
  public var leadingDimension: Int { return rowStride }
}

extension vImage.PixelBuffer: AccelerateMutableMatrixBuffer where Format: StaticPixelFormat {}

extension AccelerateMutableBuffer {
  // Lends the values as a picture one row high.
  mutating func lendRow<Format: StaticPixelFormat, R>(
    of format: Format.Type, _ body: (vImage.PixelBuffer<Format>) throws -> R
  ) rethrows -> R {
    return try withUnsafeMutableBufferPointer { values in
      let buffer = vImage_Buffer(
        data: UnsafeMutableRawPointer(values.baseAddress!), height: 1, width: vImagePixelCount(values.count),
        rowBytes: values.count * MemoryLayout<Element>.stride)
      return try body(vImage.PixelBuffer<Format>(planes: [buffer], owners: []))
    }
  }
}

extension AccelerateMutableBuffer where Element == UInt8 {
  public mutating func withUnsafePixelBuffer<R>(
    body: (vImage.PixelBuffer<vImage.Planar8>) throws -> R
  ) rethrows -> R {
    return try lendRow(of: vImage.Planar8.self, body)
  }
}

extension AccelerateMutableBuffer where Element == Float16 {
  public mutating func withUnsafePixelBuffer<R>(
    body: (vImage.PixelBuffer<vImage.Planar16F>) throws -> R
  ) rethrows -> R {
    return try lendRow(of: vImage.Planar16F.self, body)
  }
}

extension AccelerateMutableBuffer where Element == Float {
  public mutating func withUnsafePixelBuffer<R>(
    body: (vImage.PixelBuffer<vImage.PlanarF>) throws -> R
  ) rethrows -> R {
    return try lendRow(of: vImage.PlanarF.self, body)
  }
}

extension AccelerateMutableBuffer where Element == UInt16 {
  public mutating func withUnsafePixelBuffer<R>(
    body: (vImage.PixelBuffer<vImage.Planar16U>) throws -> R
  ) rethrows -> R {
    return try lendRow(of: vImage.Planar16U.self, body)
  }
}
