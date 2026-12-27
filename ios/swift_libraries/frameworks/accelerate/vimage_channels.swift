// Picking, replacing, reordering and removing channels
//
// Used by games that swap red and blue, pull out alpha, or paint one channel.
// Uses the pixel buffers and the C vImage channel calls.
//
// Main parts, in order: the shared calls, extracting, reordering, flattening, overwriting.

// A list of channel numbers as the bit mask the C calls take; channel 0 is the highest bit of four.
func channelMask(_ channels: [UInt8]) -> UInt8 {
  return channels.reduce(0) { mask, channel in
    precondition(channel < 4, "Channel numbers go from 0 to 3.")
    return mask | (8 >> channel)
  }
}

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  @usableFromInline internal typealias ExtractFunc = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, Int, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal typealias PermuteFunc = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UnsafePointer<UInt8>, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal func _extractChannel<T: StaticPixelFormat>(
    channelIndex: Int, destination: vImage.PixelBuffer<T>, extractFunc: ExtractFunc
  ) {
    precondition(channelIndex >= 0 && channelIndex < Format.channelCount, "There is no such channel.")
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    var target = destination.planes[0]
    _ = withExtendedLifetime((owners, destination.owners)) { extractFunc(&source, &target, channelIndex, 0) }
  }

  @usableFromInline internal func _permute<T: StaticPixelFormat>(
    permuteArray: [UInt8], destination: vImage.PixelBuffer<T>, permuteFunc: PermuteFunc
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    var target = destination.planes[0]
    _ = withExtendedLifetime((owners, destination.owners)) { permuteFunc(&source, &target, permuteArray, 0) }
  }

  // Runs a call that reads this buffer and others and writes the last one.
  func combine<Other: PixelFormat>(
    _ other: vImage.PixelBuffer<Other>, into destination: vImage.PixelBuffer<Format>,
    _ call: (UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>) -> Void
  ) {
    precondition(size == other.size && size == destination.size, "All buffers must be the same size.")
    var first = other.planes[0]
    var second = planes[0]
    var target = destination.planes[0]
    withExtendedLifetime((owners, other.owners, destination.owners)) { call(&first, &second, &target) }
  }

  func rewrite(
    into destination: vImage.PixelBuffer<Format>,
    _ call: (UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>) -> Void
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    var target = destination.planes[0]
    withExtendedLifetime((owners, destination.owners)) { call(&source, &target) }
  }

  func inPlace(_ call: (UnsafePointer<vImage_Buffer>) -> Void) {
    var buffer = planes[0]
    withExtendedLifetime(owners) { call(&buffer) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func extractChannel(at channelIndex: Int, destination: vImage.PixelBuffer<vImage.Planar8>) {
    _extractChannel(channelIndex: channelIndex, destination: destination) {
      vImageExtractChannel_ARGB8888($0, $1, $2, $3)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func extractChannel(at channelIndex: Int, destination: vImage.PixelBuffer<vImage.PlanarF>) {
    _extractChannel(channelIndex: channelIndex, destination: destination) {
      vImageExtractChannel_ARGBFFFF($0, $1, $2, $3)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func extractChannel(at channelIndex: Int, destination: vImage.PixelBuffer<vImage.Planar16U>) {
    _extractChannel(channelIndex: channelIndex, destination: destination) {
      vImageExtractChannel_ARGB16U($0, $1, $2, $3)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func permuteChannels(
    to permuteMap: (UInt8, UInt8, UInt8, UInt8), destination: vImage.PixelBuffer<Format>
  ) {
    _permute(permuteArray: [permuteMap.0, permuteMap.1, permuteMap.2, permuteMap.3], destination: destination) {
      vImagePermuteChannels_ARGB8888($0, $1, $2, $3)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x3 {
  public func permuteChannels(
    to permuteMap: (UInt8, UInt8, UInt8), destination: vImage.PixelBuffer<Format>
  ) {
    _permute(permuteArray: [permuteMap.0, permuteMap.1, permuteMap.2], destination: destination) {
      vImagePermuteChannels_RGB888($0, $1, $2, $3)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func permuteChannels(
    to permuteMap: (UInt8, UInt8, UInt8, UInt8), destination: vImage.PixelBuffer<Format>
  ) {
    _permute(permuteArray: [permuteMap.0, permuteMap.1, permuteMap.2, permuteMap.3], destination: destination) {
      vImagePermuteChannels_ARGB16U($0, $1, $2, $3)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx4 {
  public func permuteChannels(
    to permuteMap: (UInt8, UInt8, UInt8, UInt8), destination: vImage.PixelBuffer<Format>
  ) {
    _permute(permuteArray: [permuteMap.0, permuteMap.1, permuteMap.2, permuteMap.3], destination: destination) {
      vImagePermuteChannels_ARGB16F($0, $1, $2, $3)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func permuteChannels(
    to permuteMap: (UInt8, UInt8, UInt8, UInt8), destination: vImage.PixelBuffer<Format>
  ) {
    _permute(permuteArray: [permuteMap.0, permuteMap.1, permuteMap.2, permuteMap.3], destination: destination) {
      vImagePermuteChannels_ARGBFFFF($0, $1, $2, $3)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func flatten(
    channelOrdering: vImage.ChannelOrdering, backgroundColor: Pixel_8888, isPremultiplied: Bool,
    destination: vImage.PixelBuffer<vImage.Interleaved8x3>
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    var target = destination.planes[0]
    withExtendedLifetime((owners, destination.owners)) {
      withChannels(backgroundColor, of: UInt8.self) { color in
        switch channelOrdering {
        case .ARGB: _ = vImageFlatten_ARGB8888ToRGB888(&source, &target, color, isPremultiplied, 0)
        case .RGBA: _ = vImageFlatten_RGBA8888ToRGB888(&source, &target, color, isPremultiplied, 0)
        }
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func flatten(
    channelOrdering: vImage.ChannelOrdering, backgroundColor: Pixel_FFFF, isPremultiplied: Bool,
    destination: vImage.PixelBuffer<vImage.InterleavedFx3>
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    var target = destination.planes[0]
    withExtendedLifetime((owners, destination.owners)) {
      withChannels(backgroundColor, of: Float.self) { color in
        switch channelOrdering {
        case .ARGB: _ = vImageFlatten_ARGBFFFFToRGBFFF(&source, &target, color, isPremultiplied, 0)
        case .RGBA: _ = vImageFlatten_RGBAFFFFToRGBFFF(&source, &target, color, isPremultiplied, 0)
        }
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func overwriteChannels(withScalar scalar: Pixel_8) {
    inPlace { _ = vImageOverwriteChannelsWithScalar_Planar8(scalar, $0, 0) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16F {
  public func overwriteChannels(withScalar scalar: Pixel_16F) {
    inPlace { _ = vImageOverwriteChannelsWithScalar_Planar16F(scalar, $0, 0) }
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func overwriteChannels(withScalar scalar: Pixel_F) {
    inPlace { _ = vImageOverwriteChannelsWithScalar_PlanarF(scalar, $0, 0) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func overwriteChannels(
    _ channels: [UInt8], withScalar scalar: Pixel_8, destination: vImage.PixelBuffer<Format>
  ) {
    rewrite(into: destination) {
      _ = vImageOverwriteChannelsWithScalar_ARGB8888(scalar, $0, $1, channelMask(channels), 0)
    }
  }

  public func overwriteChannels(
    _ channels: [UInt8], withPixel pixel: Pixel_8888, destination: vImage.PixelBuffer<Format>
  ) {
    rewrite(into: destination) { source, target in
      withChannels(pixel, of: UInt8.self) { color in
        _ = vImageOverwriteChannelsWithPixel_ARGB8888(color, source, target, channelMask(channels), 0)
      }
    }
  }

  public func overwriteChannels(
    _ channels: [UInt8], withInterleavedBuffer buffer: vImage.PixelBuffer<Format>,
    destination: vImage.PixelBuffer<Format>
  ) {
    combine(buffer, into: destination) {
      _ = vImageSelectChannels_ARGB8888($0, $1, $2, channelMask(channels), 0)
    }
  }

  public func overwriteChannels(
    _ channels: [UInt8], withPlanarBuffer buffer: vImage.PixelBuffer<vImage.Planar8>,
    destination: vImage.PixelBuffer<Format>
  ) {
    combine(buffer, into: destination) {
      _ = vImageOverwriteChannels_ARGB8888($0, $1, $2, channelMask(channels), 0)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func overwriteChannels(
    _ channels: [UInt8], withScalar scalar: Pixel_F, destination: vImage.PixelBuffer<Format>
  ) {
    rewrite(into: destination) {
      _ = vImageOverwriteChannelsWithScalar_ARGBFFFF(scalar, $0, $1, channelMask(channels), 0)
    }
  }

  public func overwriteChannels(
    _ channels: [UInt8], withPixel pixel: Pixel_FFFF, destination: vImage.PixelBuffer<Format>
  ) {
    rewrite(into: destination) { source, target in
      withChannels(pixel, of: Float.self) { color in
        _ = vImageOverwriteChannelsWithPixel_ARGBFFFF(color, source, target, channelMask(channels), 0)
      }
    }
  }

  public func overwriteChannels(
    _ channels: [UInt8], withInterleavedBuffer buffer: vImage.PixelBuffer<Format>,
    destination: vImage.PixelBuffer<Format>
  ) {
    combine(buffer, into: destination) {
      _ = vImageSelectChannels_ARGBFFFF($0, $1, $2, channelMask(channels), 0)
    }
  }

  public func overwriteChannels(
    _ channels: [UInt8], withPlanarBuffer buffer: vImage.PixelBuffer<vImage.PlanarF>,
    destination: vImage.PixelBuffer<Format>
  ) {
    combine(buffer, into: destination) {
      _ = vImageOverwriteChannels_ARGBFFFF($0, $1, $2, channelMask(channels), 0)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func overwriteChannels(
    _ channels: [UInt8], withPixel pixel: Pixel_ARGB_16U, destination: vImage.PixelBuffer<Format>
  ) {
    rewrite(into: destination) { source, target in
      withChannels(pixel, of: UInt16.self) { color in
        _ = vImageOverwriteChannelsWithPixel_ARGB16U(color, source, target, channelMask(channels), 0)
      }
    }
  }
}
