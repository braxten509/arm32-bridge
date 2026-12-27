// Changing how color channels are laid out: dropping alpha, and joining luma and chroma planes.
//
// Used by games that upload three channel pixels, or that decode video frames by hand.
// Uses the pixel buffers and the C vImage video conversion.
//
// Main parts, in order: three channels out of four, video planes to color.

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  func dropAlpha<Other: StaticPixelFormat, T>(
    into destination: vImage.PixelBuffer<Other>, channelOrdering: vImage.ChannelOrdering, of type: T.Type
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    let first = channelOrdering == .ARGB ? 1 : 0
    withExtendedLifetime((owners, destination.owners)) {
      for row in 0 ..< height {
        let input = rowStart(planes[0], row, of: T.self)
        let output = rowStart(destination.planes[0], row, of: T.self)
        for column in 0 ..< width {
          for channel in 0 ..< 3 { output[column * 3 + channel] = input[column * 4 + first + channel] }
        }
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func convert(
    to destination: vImage.PixelBuffer<vImage.Interleaved8x3>, channelOrdering: vImage.ChannelOrdering
  ) {
    dropAlpha(into: destination, channelOrdering: channelOrdering, of: UInt8.self)
  }

  public func convert(
    lumaSource: vImage.PixelBuffer<vImage.Planar8>, chromaSource: vImage.PixelBuffer<vImage.Interleaved8x2>,
    conversionInfo: vImage_YpCbCrToARGB
  ) {
    var luma = lumaSource.planes[0]
    var chroma = chromaSource.planes[0]
    var colors = planes[0]
    var info = conversionInfo
    withExtendedLifetime((owners, lumaSource.owners, chromaSource.owners)) {
      _ = vImageConvert_420Yp8_CbCr8ToARGB8888(&luma, &chroma, &colors, &info, nil, 255, 0)
    }
  }

  public init(
    lumaSource: vImage.PixelBuffer<vImage.Planar8>, chromaSource: vImage.PixelBuffer<vImage.Interleaved8x2>,
    conversionInfo: vImage_YpCbCrToARGB
  ) {
    self.init(size: lumaSource.size)
    convert(lumaSource: lumaSource, chromaSource: chromaSource, conversionInfo: conversionInfo)
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func convert(
    to destination: vImage.PixelBuffer<vImage.InterleavedFx3>, channelOrdering: vImage.ChannelOrdering
  ) {
    dropAlpha(into: destination, channelOrdering: channelOrdering, of: Float.self)
  }
}
