// Moving pictures between image formats: the converter object and its pixel buffer forms.
//
// Used by games that convert between CoreGraphics images, video frames and their own layouts.
// Uses the C vImage converter calls and the pixel buffers.
//
// Main parts, in order: making converters, asking about them, converting, frames seen through a converter.

import CoreGraphics
import CoreVideo

private func made(
  _ create: (inout vImage_Error) -> vImageConverter?
) throws -> vImageConverter {
  var status: vImage_Error = 0
  let converter = create(&status)
  try checkImageError(status)
  guard let result = converter else { throw vImage.Error.internalError }
  return result
}

private func bufferKinds(
  _ codes: UnsafeRawPointer?, count: Int, colorSpace: CGColorSpace
) -> [vImage.BufferType?] {
  guard let numbers = codes else { return [] }
  return (0 ..< count).map { index in
    let number = numbers.load(fromByteOffset: index * 4, as: UInt32.self)
    return vImage.BufferType(bufferTypeCode: Int(number), model: colorSpace.model)
  }
}

extension vImageConverter {
  public static func make(
    sourceFormat: vImage_CGImageFormat, destinationFormat: vImage_CGImageFormat,
    flags options: vImage.Options = .noFlags
  ) throws -> vImageConverter {
    var source = sourceFormat
    var destination = destinationFormat
    return try made { status in
      takeOwned(vImageConverter_CreateWithCGImageFormat(&source, &destination, nil, options.rawValue, &status))
    }
  }

  public static func make(
    sourceFormat: vImage_CGImageFormat, destinationFormat: vImageCVImageFormat,
    flags options: vImage.Options = .noFlags
  ) throws -> vImageConverter {
    var source = sourceFormat
    return try made { status in
      takeOwned(vImageConverter_CreateForCGToCVImageFormat(
        &source, destinationFormat, nil, options.rawValue, &status))
    }
  }

  public static func make(
    sourceFormat: vImageCVImageFormat, destinationFormat: vImage_CGImageFormat,
    flags options: vImage.Options = .noFlags
  ) throws -> vImageConverter {
    var destination = destinationFormat
    return try made { status in
      takeOwned(vImageConverter_CreateForCVToCGImageFormat(
        sourceFormat, &destination, nil, options.rawValue, &status))
    }
  }

  public static func make(
    sourceFormat: vImage_CGImageFormat, destinationFormat: vImage_CGImageFormat,
    colorConversionInfo: CGColorConversionInfo
  ) throws -> vImageConverter {
    var source = sourceFormat
    var destination = destinationFormat
    return try made { status in
      takeOwned(vImageConverter_CreateWithCGColorConversionInfo(
        colorConversionInfo, &source, &destination, nil, 0, &status))
    }
  }

  public var sourceBufferCount: Int { return Int(vImageConverter_GetNumberOfSourceBuffers(self)) }
  public var destinationBufferCount: Int { return Int(vImageConverter_GetNumberOfDestinationBuffers(self)) }

  public func sourceBuffers(colorSpace: CGColorSpace) -> [vImage.BufferType?] {
    let codes = vImageConverter_GetSourceBufferOrder(self).map { UnsafeRawPointer($0) }
    return bufferKinds(codes, count: sourceBufferCount, colorSpace: colorSpace)
  }

  public func destinationBuffers(colorSpace: CGColorSpace) -> [vImage.BufferType?] {
    let codes = vImageConverter_GetDestinationBufferOrder(self).map { UnsafeRawPointer($0) }
    return bufferKinds(codes, count: destinationBufferCount, colorSpace: colorSpace)
  }

  public func mustOperateOutOfPlace(
    source: vImage_Buffer, destination: vImage_Buffer, flags options: vImage.Options = .noFlags
  ) throws -> Bool {
    var input = source
    var output = destination
    let status = vImageConverter_MustOperateOutOfPlace(self, &input, &output, options.rawValue)
    if status == vImage.Error.outOfPlaceOperationRequired.rawValue { return true }
    try checkImageError(status)
    return false
  }

  public func convert(
    source: vImage_Buffer, destination: inout vImage_Buffer, flags options: vImage.Options = .noFlags
  ) throws {
    var input = source
    try checkImageError(vImageConvert_AnyToAny(self, &input, &destination, nil, options.rawValue))
  }

  public func convert<Src: SinglePlanePixelFormat, Dest: SinglePlanePixelFormat>(
    from source: vImage.PixelBuffer<Src>, to destination: vImage.PixelBuffer<Dest>
  ) throws {
    try convert(from: [source], to: [destination])
  }

  public func convert<F1: SinglePlanePixelFormat, F2: SinglePlanePixelFormat>(
    from sources: [vImage.PixelBuffer<F1>], to destinations: [vImage.PixelBuffer<F2>]
  ) throws {
    precondition(sources.count == sourceBufferCount, "Wrong number of source buffers.")
    precondition(destinations.count == destinationBufferCount, "Wrong number of destination buffers.")
    let inputs = sources.map { $0.planes[0] }
    let outputs = destinations.map { $0.planes[0] }
    try withExtendedLifetime((sources, destinations)) {
      try checkImageError(vImageConvert_AnyToAny(self, inputs, outputs, nil, 0))
    }
  }

  // Buffers that point into a locked frame, in the order the converter reads or writes them.
  private func frameViews(
    of frame: CVPixelBuffer, count: Int,
    fill: (UnsafeMutablePointer<vImage_Buffer>) -> vImage_Error
  ) throws -> [vImage.PixelBuffer<vImage.DynamicPixelFormat>] {
    var buffers = [vImage_Buffer](repeating: vImage_Buffer(), count: count)
    try checkImageError(buffers.withUnsafeMutableBufferPointer { fill($0.baseAddress!) })
    let keeper = PixelMemory { withExtendedLifetime(frame) {} }
    return buffers.map { vImage.PixelBuffer<vImage.DynamicPixelFormat>(planes: [$0], owners: [keeper]) }
  }

  public func makeCVToCGPixelBuffers(
    referencing lockedCVPixelBuffer: CVPixelBuffer
  ) throws -> [vImage.PixelBuffer<vImage.DynamicPixelFormat>] {
    return try frameViews(of: lockedCVPixelBuffer, count: sourceBufferCount) { buffers in
      vImageBuffer_InitForCopyFromCVPixelBuffer(buffers, self, lockedCVPixelBuffer, 0)
    }
  }

  public func makeCGToCVPixelBuffers(
    referencing lockedCVPixelBuffer: CVPixelBuffer
  ) throws -> [vImage.PixelBuffer<vImage.DynamicPixelFormat>] {
    return try frameViews(of: lockedCVPixelBuffer, count: destinationBufferCount) { buffers in
      vImageBuffer_InitForCopyToCVPixelBuffer(buffers, self, lockedCVPixelBuffer, 0)
    }
  }
}
