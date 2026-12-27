// Flood filling a region, and simple per sample math on float pictures.
//
// Used by games with paint bucket tools, and ones that mix or limit float textures.
// Uses the pixel buffers and the C vImage flood fill calls.
//
// Main parts, in order: flood fill, limiting, thresholds, mixing two pictures.

import CoreGraphics

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func floodFill(from seed: CGPoint, newColor: Pixel_8, connectivity: vImage.FloodFillConnectivity) {
    var buffer = planes[0]
    withExtendedLifetime(owners) {
      _ = vImageFloodFill_Planar8(
        &buffer, nil, vImagePixelCount(seed.x), vImagePixelCount(seed.y), newColor, connectivity.rawValue, 0)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16U {
  public func floodFill(from seed: CGPoint, newColor: Pixel_16U, connectivity: vImage.FloodFillConnectivity) {
    var buffer = planes[0]
    withExtendedLifetime(owners) {
      _ = vImageFloodFill_Planar16U(
        &buffer, nil, vImagePixelCount(seed.x), vImagePixelCount(seed.y), newColor, connectivity.rawValue, 0)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func floodFill(from seed: CGPoint, newColor: Pixel_8888, connectivity: vImage.FloodFillConnectivity) {
    var buffer = planes[0]
    withExtendedLifetime(owners) {
      withChannels(newColor, of: UInt8.self) { color in
        _ = vImageFloodFill_ARGB8888(
          &buffer, nil, vImagePixelCount(seed.x), vImagePixelCount(seed.y), color, connectivity.rawValue, 0)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func floodFill(
    from seed: CGPoint, newColor: Pixel_ARGB_16U, connectivity: vImage.FloodFillConnectivity
  ) {
    var buffer = planes[0]
    withExtendedLifetime(owners) {
      withChannels(newColor, of: UInt16.self) { color in
        _ = vImageFloodFill_ARGB16U(
          &buffer, nil, vImagePixelCount(seed.x), vImagePixelCount(seed.y), color, connectivity.rawValue, 0)
      }
    }
  }
}

extension vImage.PixelBuffer where Format: StaticPixelFormat, Format.ComponentType == Float {
  // Writes a function of each sample of this picture and another one.
  private func combineSamples(
    _ other: vImage.PixelBuffer<Format>, into destination: vImage.PixelBuffer<Format>,
    _ value: (Float, Float) -> Float
  ) {
    precondition(size == destination.size && size == other.size, "All buffers must be the same size.")
    let perRow = width * Format.channelCount
    withExtendedLifetime((owners, other.owners, destination.owners)) {
      for row in 0 ..< height {
        let first = rowStart(planes[0], row, of: Float.self)
        let second = rowStart(other.planes[0], row, of: Float.self)
        let output = rowStart(destination.planes[0], row, of: Float.self)
        for column in 0 ..< perRow { output[column] = value(first[column], second[column]) }
      }
    }
  }

  public func clip(to bounds: ClosedRange<Float>, destination: vImage.PixelBuffer<Format>) {
    combineSamples(self, into: destination) { value, _ in min(max(value, bounds.lowerBound), bounds.upperBound) }
  }

  public func colorThreshold(_ threshold: Float, destination: vImage.PixelBuffer<Format>) {
    combineSamples(self, into: destination) { value, _ in value > threshold ? 1 : 0 }
  }

  public func linearInterpolate(
    bufferB: vImage.PixelBuffer<Format>, interpolationConstant: Float, destination: vImage.PixelBuffer<Format>
  ) {
    combineSamples(bufferB, into: destination) { first, second in
      first + (second - first) * interpolationConstant
    }
  }
}
