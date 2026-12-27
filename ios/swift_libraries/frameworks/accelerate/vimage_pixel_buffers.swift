// A picture in memory: one rectangle of pixels, or one rectangle for each plane.
//
// Used by games that call the Swift form of vImage, and by every operation in this library.
// Uses the pixel formats and the C vImage_Buffer.
//
// Main parts, in order: the memory owner, sizes, the buffer, making buffers, reaching the pixels.

import CoreGraphics
import CoreVideo

// The one owner of pixel memory, shared by every buffer that looks at it.
final class PixelMemory {
  private let release: () -> Void

  init(release: @escaping () -> Void = {}) { self.release = release }

  deinit { release() }

  static func allocate(rowBytes: Int, height: Int) -> (data: UnsafeMutableRawPointer, owner: PixelMemory) {
    let data = UnsafeMutableRawPointer.allocate(byteCount: max(rowBytes * height, 1), alignment: 64)
    data.initializeMemory(as: UInt8.self, repeating: 0, count: max(rowBytes * height, 1))
    return (data, PixelMemory { data.deallocate() })
  }
}

// Rows start on 64 byte edges so that the C side can read them in wide pieces.
func alignedRowBytes(_ width: Int, bitsPerPixel: Int) -> Int {
  return ((width * bitsPerPixel + 7) / 8 + 63) & ~63
}

func pixelData(_ buffer: vImage_Buffer) -> UnsafeMutableRawPointer {
  let data: UnsafeMutableRawPointer = buffer.data
  return data
}

extension vImage {
  public struct Size: Equatable {
    public let width: Int
    public let height: Int

    public init(width: Int, height: Int) {
      self.width = width
      self.height = height
    }

    public init(width: vImagePixelCount, height: vImagePixelCount) {
      self.init(width: Int(width), height: Int(height))
    }

    public init?<T: BinaryInteger>(exactWidth: T, height: T) {
      guard let width = Int(exactly: exactWidth), let height = Int(exactly: height) else { return nil }
      self.init(width: width, height: height)
    }

    public init?<T: BinaryFloatingPoint>(exactWidth: T, height: T) {
      guard let width = Int(exactly: exactWidth), let height = Int(exactly: height) else { return nil }
      self.init(width: width, height: height)
    }

    public init?(exactly size: CGSize) {
      self.init(exactWidth: size.width, height: size.height)
    }

    public init(cvPixelBuffer: CVPixelBuffer) {
      self.init(width: CVPixelBufferGetWidth(cvPixelBuffer), height: CVPixelBufferGetHeight(cvPixelBuffer))
    }
  }

  public struct PixelBuffer<Format: PixelFormat> {
    // One entry for a single plane format, one for each plane otherwise.
    var planes: [vImage_Buffer]
    let owners: [PixelMemory]

    init(planes: [vImage_Buffer], owners: [PixelMemory]) {
      self.planes = planes
      self.owners = owners
    }

    public var size: Size { return Size(width: width, height: height) }
    public var width: Int { return Int(planes[0].width) }
    public var height: Int { return Int(planes[0].height) }
  }
}

extension vImage.PixelBuffer {
  static func newPlanes(width: Int, height: Int, bitsPerPixel: Int, count: Int) -> vImage.PixelBuffer<Format> {
    var planes: [vImage_Buffer] = []
    var owners: [PixelMemory] = []
    let rowBytes = alignedRowBytes(width, bitsPerPixel: bitsPerPixel)
    for _ in 0 ..< count {
      let memory = PixelMemory.allocate(rowBytes: rowBytes, height: height)
      planes.append(vImage_Buffer(
        data: memory.data, height: vImagePixelCount(height), width: vImagePixelCount(width), rowBytes: rowBytes))
      owners.append(memory.owner)
    }
    return vImage.PixelBuffer<Format>(planes: planes, owners: owners)
  }
}

extension vImage.PixelBuffer where Format: SinglePlanePixelFormat {
  @usableFromInline internal var vImageBuffer: vImage_Buffer { return planes[0] }

  public func withUnsafeVImageBuffer<R>(_ body: (vImage_Buffer) throws -> R) rethrows -> R {
    return try withExtendedLifetime(owners) { try body(planes[0]) }
  }

  public func withUnsafePointerToVImageBuffer<R>(_ body: (UnsafePointer<vImage_Buffer>) throws -> R) rethrows -> R {
    var buffer = planes[0]
    return try withExtendedLifetime(owners) {
      try withUnsafePointer(to: &buffer) { try body($0) }
    }
  }

  // The caller keeps the memory alive; nothing is freed here.
  public init(data: UnsafeMutableRawPointer, width: Int, height: Int, byteCountPerRow: Int, pixelFormat: Format.Type) {
    let buffer = vImage_Buffer(
      data: data, height: vImagePixelCount(height), width: vImagePixelCount(width), rowBytes: byteCountPerRow)
    self.init(planes: [buffer], owners: [])
  }
}

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  public init(
    data: UnsafeMutableRawPointer, width: Int, height: Int, byteCountPerRow: Int? = nil,
    pixelFormat: Format.Type = Format.self
  ) {
    let rowBytes = byteCountPerRow ?? width * Format.bitCountPerPixel / 8
    let buffer = vImage_Buffer(
      data: data, height: vImagePixelCount(height), width: vImagePixelCount(width), rowBytes: rowBytes)
    self.init(planes: [buffer], owners: [])
  }

  public init(width: Int, height: Int, pixelFormat: Format.Type = Format.self) {
    self = Self.newPlanes(width: width, height: height, bitsPerPixel: Format.bitCountPerPixel, count: 1)
  }

  public init(size: vImage.Size, pixelFormat: Format.Type = Format.self) {
    self.init(width: size.width, height: size.height, pixelFormat: pixelFormat)
  }
}

extension vImage.PixelBuffer where Format: MultiplePlanePixelFormat {
  public init(size: vImage.Size, pixelFormat: Format.Type = Format.self) {
    self = Self.newPlanes(
      width: size.width, height: size.height, bitsPerPixel: Format.bitCountPerPlanarPixel, count: Format.planeCount)
  }

  public init(
    planarBuffers: [vImage.PixelBuffer<Format.PlanarPixelFormat>], pixelFormat: Format.Type = Format.self
  ) {
    precondition(planarBuffers.count == Format.planeCount, "There must be one buffer for each plane.")
    precondition(planarBuffers.allSatisfy { $0.size == planarBuffers[0].size }, "All planes must be the same size.")
    self.init(planes: planarBuffers.map { $0.planes[0] }, owners: planarBuffers.flatMap { $0.owners })
  }

  @usableFromInline internal var vImageBuffers: [vImage_Buffer] { return planes }

  @usableFromInline internal var pixelBuffers: [vImage.PixelBuffer<Format.PlanarPixelFormat>] {
    return (0 ..< planes.count).map { self[$0] }
  }

  @usableFromInline internal subscript(index: Int) -> vImage.PixelBuffer<Format.PlanarPixelFormat> {
    return vImage.PixelBuffer<Format.PlanarPixelFormat>(planes: [planes[index]], owners: owners)
  }

  public func withUnsafeVImageBuffers<R>(_ body: ([vImage_Buffer]) throws -> R) rethrows -> R {
    return try withExtendedLifetime(owners) { try body(planes) }
  }

  public func withUnsafePixelBuffers<R>(
    _ body: ([vImage.PixelBuffer<Format.PlanarPixelFormat>]) throws -> R
  ) rethrows -> R {
    return try body(pixelBuffers)
  }

  public func withUnsafePixelBuffer<R>(
    at index: Int, _ body: (vImage.PixelBuffer<Format.PlanarPixelFormat>) throws -> R
  ) rethrows -> R {
    return try body(self[index])
  }
}
