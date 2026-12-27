// Changing the number type of every sample: bytes, 16 bit whole numbers, half and full precision.
//
// Used by games that prepare pictures for math and turn the results back into pixels.
// Uses the C vImage conversions, which see an interleaved row as one wider row of samples.
//
// Main parts, in order: the shared call, planar, two channel, four channel 8 bit and float formats,
// four channel 16 bit formats.

typealias PlaneConversion = (UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>) -> vImage_Error

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  // The first plane as a plain rectangle of samples, one for each channel.
  var samples: vImage_Buffer {
    var buffer = planes[0]
    buffer.width *= vImagePixelCount(Format.channelCount)
    return buffer
  }

  func convertSamples<Other: StaticPixelFormat>(
    into destination: vImage.PixelBuffer<Other>, _ conversion: PlaneConversion
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    precondition(Format.channelCount == Other.channelCount, "Both formats must have the same channels.")
    var source = samples
    var target = destination.samples
    _ = withExtendedLifetime((owners, destination.owners)) { conversion(&source, &target) }
  }
}

private func bytesToFloats(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_Planar8toPlanarF(source, result, 1, 0, 0)
}

private func floatsToBytes(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_PlanarFtoPlanar8(source, result, 1, 0, 0)
}

private func bytesToWords(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_Planar8To16U(source, result, 0)
}

private func wordsToBytes(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_16UToPlanar8(source, result, 0)
}

private func wordsToFloats(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_16UToF(source, result, 0, 1 / 65535, 0)
}

private func floatsToWords(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_FTo16U(source, result, 0, 1 / 65535, 0)
}

private func bytesToHalves(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_Planar8toPlanar16F(source, result, 0)
}

private func halvesToBytes(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_Planar16FtoPlanar8(source, result, 0)
}

private func halvesToFloats(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_Planar16FtoPlanarF(source, result, 0)
}

private func floatsToHalves(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_PlanarFtoPlanar16F(source, result, 0)
}

private func halvesToWords(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_16Fto16U(source, result, 0)
}

private func wordsToHalves(_ source: UnsafePointer<vImage_Buffer>, _ result: UnsafePointer<vImage_Buffer>) -> Int {
  return vImageConvert_16Uto16F(source, result, 0)
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func convert(to destination: vImage.PixelBuffer<vImage.PlanarF>) {
    convertSamples(into: destination, bytesToFloats)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Planar16F>) {
    convertSamples(into: destination, bytesToHalves)
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func convert(to destination: vImage.PixelBuffer<vImage.Planar8>) {
    convertSamples(into: destination, floatsToBytes)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Planar16F>) {
    convertSamples(into: destination, floatsToHalves)
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16F {
  public func convert(to destination: vImage.PixelBuffer<vImage.Planar16U>) {
    convertSamples(into: destination, halvesToWords)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Planar8>) {
    convertSamples(into: destination, halvesToBytes)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.PlanarF>) {
    convertSamples(into: destination, halvesToFloats)
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16U {
  public func convert(to destination: vImage.PixelBuffer<vImage.Planar16F>) {
    convertSamples(into: destination, wordsToHalves)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx2 {
  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved8x2>) {
    convertSamples(into: destination, halvesToBytes)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved16Ux2>) {
    convertSamples(into: destination, halvesToWords)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.InterleavedFx2>) {
    convertSamples(into: destination, halvesToFloats)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux2 {
  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved16Fx2>) {
    convertSamples(into: destination, wordsToHalves)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x2 {
  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved16Fx2>) {
    convertSamples(into: destination, bytesToHalves)
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx2 {
  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved16Fx2>) {
    convertSamples(into: destination, floatsToHalves)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x3 {
  public func convert(to destination: vImage.PixelBuffer<vImage.InterleavedFx3>) {
    convertSamples(into: destination, bytesToFloats)
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx3 {
  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved8x3>) {
    convertSamples(into: destination, floatsToBytes)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public init(planarBuffers: [vImage.PixelBuffer<vImage.PlanarF>]) {
    let floats = vImage.PixelBuffer<vImage.InterleavedFx4>(planarBuffers: planarBuffers)
    self.init(size: floats.size)
    floats.convertSamples(into: self, floatsToBytes)
  }

  public func planarBuffers() -> [vImage.PixelBuffer<vImage.PlanarF>] {
    let floats = vImage.PixelBuffer<vImage.InterleavedFx4>(size: size)
    convertSamples(into: floats, bytesToFloats)
    return floats.planarBuffers()
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.InterleavedFx4>) {
    convertSamples(into: destination, bytesToFloats)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved16Ux4>) {
    convertSamples(into: destination, bytesToWords)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved16Fx4>) {
    convertSamples(into: destination, bytesToHalves)
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public init(interleavedBuffer: vImage.PixelBuffer<vImage.Interleaved8x4>) {
    self.init(size: interleavedBuffer.size)
    interleavedBuffer.convertSamples(into: self, bytesToFloats)
  }

  public func planarBuffers() -> [vImage.PixelBuffer<vImage.Planar8>] {
    let bytes = vImage.PixelBuffer<vImage.Interleaved8x4>(size: size)
    convertSamples(into: bytes, floatsToBytes)
    return bytes.planarBuffers()
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved8x4>) {
    convertSamples(into: destination, floatsToBytes)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved16Ux4>) {
    convertSamples(into: destination, floatsToWords)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved16Fx4>) {
    convertSamples(into: destination, floatsToHalves)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx4 {
  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved16Ux4>) {
    convertSamples(into: destination, halvesToWords)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved8x4>) {
    convertSamples(into: destination, halvesToBytes)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.InterleavedFx4>) {
    convertSamples(into: destination, halvesToFloats)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func convert(to destination: vImage.PixelBuffer<vImage.InterleavedFx4>) {
    convertSamples(into: destination, wordsToFloats)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved8x4>) {
    convertSamples(into: destination, wordsToBytes)
  }

  public func convert(to destination: vImage.PixelBuffer<vImage.Interleaved16Fx4>) {
    convertSamples(into: destination, wordsToHalves)
  }
}
