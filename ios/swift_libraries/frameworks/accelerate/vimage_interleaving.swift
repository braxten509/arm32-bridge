// Joining planes into interleaved pixels and splitting them apart again.
//
// Used by games that need one channel on its own, or that were handed separate planes.
// Uses the pixel buffers; channels are only moved, never changed.
//
// Main parts, in order: the shared loops, interleaved formats, grouped planar formats.

func rowStart<T>(_ buffer: vImage_Buffer, _ row: Int, of type: T.Type) -> UnsafeMutablePointer<T> {
  return (pixelData(buffer) + row * buffer.rowBytes).assumingMemoryBound(to: T.self)
}

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  func gather<Plane: StaticPixelFormat, T>(_ sources: [vImage.PixelBuffer<Plane>], of type: T.Type) {
    precondition(sources.count == Format.channelCount, "There must be one buffer for each channel.")
    precondition(sources.allSatisfy { $0.size == size }, "All buffers must be the same size.")
    let channels = sources.count
    withExtendedLifetime((sources, owners)) {
      for row in 0 ..< height {
        let output = rowStart(planes[0], row, of: T.self)
        for (channel, source) in sources.enumerated() {
          let input = rowStart(source.planes[0], row, of: T.self)
          for column in 0 ..< width { output[column * channels + channel] = input[column] }
        }
      }
    }
  }

  func scatter<Plane: StaticPixelFormat, T>(into destinations: [vImage.PixelBuffer<Plane>], of type: T.Type) {
    precondition(destinations.count == Format.channelCount, "There must be one buffer for each channel.")
    precondition(destinations.allSatisfy { $0.size == size }, "All buffers must be the same size.")
    let channels = destinations.count
    withExtendedLifetime((destinations, owners)) {
      for row in 0 ..< height {
        let input = rowStart(planes[0], row, of: T.self)
        for (channel, destination) in destinations.enumerated() {
          let output = rowStart(destination.planes[0], row, of: T.self)
          for column in 0 ..< width { output[column] = input[column * channels + channel] }
        }
      }
    }
  }

  func separated<Plane: StaticPixelFormat, T>(
    _ plane: Plane.Type, of type: T.Type
  ) -> [vImage.PixelBuffer<Plane>] {
    let result = (0 ..< Format.channelCount).map { _ in vImage.PixelBuffer<Plane>(size: size) }
    scatter(into: result, of: T.self)
    return result
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x2 {
  public init(planarBuffers: [vImage.PixelBuffer<vImage.Planar8>]) {
    self.init(size: planarBuffers[0].size)
    gather(planarBuffers, of: UInt8.self)
  }

  public func planarBuffers() -> [vImage.PixelBuffer<vImage.Planar8>] {
    return separated(vImage.Planar8.self, of: UInt8.self)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x3 {
  public init(planarBuffers: [vImage.PixelBuffer<vImage.Planar8>]) {
    self.init(size: planarBuffers[0].size)
    gather(planarBuffers, of: UInt8.self)
  }

  public func planarBuffers() -> [vImage.PixelBuffer<vImage.Planar8>] {
    return separated(vImage.Planar8.self, of: UInt8.self)
  }

  public func interleave(planarSourceBuffers: [vImage.PixelBuffer<vImage.Planar8>]) {
    gather(planarSourceBuffers, of: UInt8.self)
  }

  public func deinterleave(planarDestinationBuffers: [vImage.PixelBuffer<vImage.Planar8>]) {
    scatter(into: planarDestinationBuffers, of: UInt8.self)
  }

  public func deinterleave(destination: vImage.PixelBuffer<vImage.Planar8x3>) {
    scatter(into: destination.pixelBuffers, of: UInt8.self)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public init(planarBuffers: [vImage.PixelBuffer<vImage.Planar8>]) {
    self.init(size: planarBuffers[0].size)
    gather(planarBuffers, of: UInt8.self)
  }

  public func planarBuffers() -> [vImage.PixelBuffer<vImage.Planar8>] {
    return separated(vImage.Planar8.self, of: UInt8.self)
  }

  public func interleave(planarSourceBuffers: [vImage.PixelBuffer<vImage.Planar8>]) {
    gather(planarSourceBuffers, of: UInt8.self)
  }

  public func deinterleave(planarDestinationBuffers: [vImage.PixelBuffer<vImage.Planar8>]) {
    scatter(into: planarDestinationBuffers, of: UInt8.self)
  }

  public func deinterleave(destination: vImage.PixelBuffer<vImage.Planar8x4>) {
    scatter(into: destination.pixelBuffers, of: UInt8.self)
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx2 {
  public init(planarBuffers: [vImage.PixelBuffer<vImage.PlanarF>]) {
    self.init(size: planarBuffers[0].size)
    gather(planarBuffers, of: Float.self)
  }

  public func planarBuffers() -> [vImage.PixelBuffer<vImage.PlanarF>] {
    return separated(vImage.PlanarF.self, of: Float.self)
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx3 {
  public init(planarBuffers: [vImage.PixelBuffer<vImage.PlanarF>]) {
    self.init(size: planarBuffers[0].size)
    gather(planarBuffers, of: Float.self)
  }

  public func planarBuffers() -> [vImage.PixelBuffer<vImage.PlanarF>] {
    return separated(vImage.PlanarF.self, of: Float.self)
  }

  public func interleave(planarSourceBuffers: [vImage.PixelBuffer<vImage.PlanarF>]) {
    gather(planarSourceBuffers, of: Float.self)
  }

  public func deinterleave(planarDestinationBuffers: [vImage.PixelBuffer<vImage.PlanarF>]) {
    scatter(into: planarDestinationBuffers, of: Float.self)
  }

  public func deinterleave(destination: vImage.PixelBuffer<vImage.PlanarFx3>) {
    scatter(into: destination.pixelBuffers, of: Float.self)
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public init(planarBuffers: [vImage.PixelBuffer<vImage.PlanarF>]) {
    self.init(size: planarBuffers[0].size)
    gather(planarBuffers, of: Float.self)
  }

  public func planarBuffers() -> [vImage.PixelBuffer<vImage.PlanarF>] {
    return separated(vImage.PlanarF.self, of: Float.self)
  }

  public func interleave(planarSourceBuffers: [vImage.PixelBuffer<vImage.PlanarF>]) {
    gather(planarSourceBuffers, of: Float.self)
  }

  public func deinterleave(planarDestinationBuffers: [vImage.PixelBuffer<vImage.PlanarF>]) {
    scatter(into: planarDestinationBuffers, of: Float.self)
  }

  public func deinterleave(destination: vImage.PixelBuffer<vImage.PlanarFx4>) {
    scatter(into: destination.pixelBuffers, of: Float.self)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx4 {
  public func interleave(planarSourceBuffers: [vImage.PixelBuffer<vImage.Planar16F>]) {
    gather(planarSourceBuffers, of: Pixel_16F.self)
  }

  public func deinterleave(planarDestinationBuffers: [vImage.PixelBuffer<vImage.Planar16F>]) {
    scatter(into: planarDestinationBuffers, of: Pixel_16F.self)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public init(planarBuffers: [vImage.PixelBuffer<vImage.Planar16U>]) {
    self.init(size: planarBuffers[0].size)
    gather(planarBuffers, of: UInt16.self)
  }

  public func planarBuffers() -> [vImage.PixelBuffer<vImage.Planar16U>] {
    return separated(vImage.Planar16U.self, of: UInt16.self)
  }

  public func interleave(planarSourceBuffers: [vImage.PixelBuffer<vImage.Planar16U>]) {
    gather(planarSourceBuffers, of: UInt16.self)
  }

  public func deinterleave(planarDestinationBuffers: [vImage.PixelBuffer<vImage.Planar16U>]) {
    scatter(into: planarDestinationBuffers, of: UInt16.self)
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8x3 {
  public init(interleavedBuffer: vImage.PixelBuffer<vImage.Interleaved8x3>) {
    self.init(size: interleavedBuffer.size)
    interleavedBuffer.scatter(into: pixelBuffers, of: UInt8.self)
  }

  public func interleave(destination: vImage.PixelBuffer<vImage.Interleaved8x3>) {
    destination.gather(pixelBuffers, of: UInt8.self)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved8x3>) {
    interleave(destination: destination)
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8x4 {
  public init(interleavedBuffer: vImage.PixelBuffer<vImage.Interleaved8x4>) {
    self.init(size: interleavedBuffer.size)
    interleavedBuffer.scatter(into: pixelBuffers, of: UInt8.self)
  }

  public func interleave(destination: vImage.PixelBuffer<vImage.Interleaved8x4>) {
    destination.gather(pixelBuffers, of: UInt8.self)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved8x4>) {
    interleave(destination: destination)
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarFx3 {
  public init(interleavedBuffer: vImage.PixelBuffer<vImage.InterleavedFx3>) {
    self.init(size: interleavedBuffer.size)
    interleavedBuffer.scatter(into: pixelBuffers, of: Float.self)
  }

  public func interleave(destination: vImage.PixelBuffer<vImage.InterleavedFx3>) {
    destination.gather(pixelBuffers, of: Float.self)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.InterleavedFx3>) {
    interleave(destination: destination)
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarFx4 {
  public init(interleavedBuffer: vImage.PixelBuffer<vImage.InterleavedFx4>) {
    self.init(size: interleavedBuffer.size)
    interleavedBuffer.scatter(into: pixelBuffers, of: Float.self)
  }

  public func interleave(destination: vImage.PixelBuffer<vImage.InterleavedFx4>) {
    destination.gather(pixelBuffers, of: Float.self)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.InterleavedFx4>) {
    interleave(destination: destination)
  }
}
