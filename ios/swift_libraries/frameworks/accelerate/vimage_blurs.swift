// Neighbourhood filters: convolutions, box and tent blurs
//
// Used by games that blur, sharpen or find edges.
// Uses the pixel buffers and the C vImage convolution calls.
//
// Main parts, in order: kernels, the shared helpers, separable filters, box and tent blurs.

extension vImage {
  public struct ConvolutionKernel {
    public static let gaussian1Dx3: [Float] = [1, 2, 1].map { $0 / 4 }
    public static let gaussian1Dx5: [Float] = [1, 4, 6, 4, 1].map { $0 / 16 }
    public static let gaussian1Dx7: [Float] = [1, 6, 15, 20, 15, 6, 1].map { $0 / 64 }
  }

  public struct ConvolutionKernel2D<ComponentType> {
    public let width: vImagePixelCount
    public let height: vImagePixelCount
    public let values: [ComponentType]

    public init(values: [ComponentType], width: Int, height: Int) {
      precondition(values.count == width * height, "The kernel values do not fill the kernel.")
      self.values = values
      self.width = vImagePixelCount(width)
      self.height = vImagePixelCount(height)
    }

    public init(values: [ComponentType], size: Size) {
      self.init(values: values, width: size.width, height: size.height)
    }
  }
}

extension vImage.PixelBuffer {
  // Filters read neighbours, so no plane may be filtered onto itself.
  func filterPlanes(
    into destination: vImage.PixelBuffer<Format>,
    _ call: (UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>) -> Void
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    withExtendedLifetime((owners, destination.owners)) {
      for index in planes.indices {
        var source = planes[index]
        var target = destination.planes[index]
        precondition(pixelData(source) != pixelData(target), "Source and destination must be different memory.")
        call(&source, &target)
      }
    }
  }
}

private func odd(_ value: Int) -> UInt32 {
  return UInt32(value) | 1
}

private func checkOdd(_ horizontal: [Float], _ vertical: [Float]) {
  precondition(horizontal.count & 1 == 1, "The horizontal kernel must have an odd number of values.")
  precondition(vertical.count & 1 == 1, "The vertical kernel must have an odd number of values.")
}

extension vImage.PixelBuffer where Format: MultiplePlanePixelFormat, Format.ComponentType == UInt8 {
  public func separableConvolve(
    horizontalKernel: [Float], verticalKernel: [Float], bias: Float = 0, edgeMode: vImage.EdgeMode<Pixel_16U>,
    destination: vImage.PixelBuffer<Format>
  ) {
    checkOdd(horizontalKernel, verticalKernel)
    let edges = edgeMode.vImageFlags
    filterPlanes(into: destination) { source, target in
      _ = vImageSepConvolve_Planar8(
          source, target, nil, 0, 0, horizontalKernel, UInt32(horizontalKernel.count),
          verticalKernel, UInt32(verticalKernel.count), bias, edgeMode.backgroundColor ?? Pixel_16U(0), edges)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func separableConvolve(
    horizontalKernel: [Float], verticalKernel: [Float], bias: Float = 0, edgeMode: vImage.EdgeMode<Pixel_16U>,
    destination: vImage.PixelBuffer<Format>
  ) {
    checkOdd(horizontalKernel, verticalKernel)
    let edges = edgeMode.vImageFlags
    filterPlanes(into: destination) { source, target in
      _ = vImageSepConvolve_Planar8(
          source, target, nil, 0, 0, horizontalKernel, UInt32(horizontalKernel.count),
          verticalKernel, UInt32(verticalKernel.count), bias, edgeMode.backgroundColor ?? Pixel_16U(0), edges)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16F {
  public func separableConvolve(
    horizontalKernel: [Float], verticalKernel: [Float], bias: Float = 0, edgeMode: vImage.EdgeMode<Pixel_16F>,
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) {
    checkOdd(horizontalKernel, verticalKernel)
    let edges = edgeMode.vImageFlags | accumulatorFlags(useFloat16Accumulator)
    filterPlanes(into: destination) { source, target in
      _ = vImageSepConvolve_Planar16F(
          source, target, nil, 0, 0, horizontalKernel, UInt32(horizontalKernel.count),
          verticalKernel, UInt32(verticalKernel.count), bias, edgeMode.backgroundColor ?? Pixel_16F(0), edges)
    }
  }
}

extension vImage.PixelBuffer where Format: MultiplePlanePixelFormat, Format.ComponentType == Float {
  public func separableConvolve(
    horizontalKernel: [Float], verticalKernel: [Float], bias: Float = 0, edgeMode: vImage.EdgeMode<Pixel_F>,
    destination: vImage.PixelBuffer<Format>
  ) {
    checkOdd(horizontalKernel, verticalKernel)
    let edges = edgeMode.vImageFlags
    filterPlanes(into: destination) { source, target in
      _ = vImageSepConvolve_PlanarF(
          source, target, nil, 0, 0, horizontalKernel, UInt32(horizontalKernel.count),
          verticalKernel, UInt32(verticalKernel.count), bias, edgeMode.backgroundColor ?? Pixel_F(0), edges)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func separableConvolve(
    horizontalKernel: [Float], verticalKernel: [Float], bias: Float = 0, edgeMode: vImage.EdgeMode<Pixel_F>,
    destination: vImage.PixelBuffer<Format>
  ) {
    checkOdd(horizontalKernel, verticalKernel)
    let edges = edgeMode.vImageFlags
    filterPlanes(into: destination) { source, target in
      _ = vImageSepConvolve_PlanarF(
          source, target, nil, 0, 0, horizontalKernel, UInt32(horizontalKernel.count),
          verticalKernel, UInt32(verticalKernel.count), bias, edgeMode.backgroundColor ?? Pixel_F(0), edges)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func separableConvolve(
    horizontalKernel: [Float], verticalKernel: [Float], bias: Float = 0, edgeMode: vImage.EdgeMode<Pixel_8888>,
    destination: vImage.PixelBuffer<Format>
  ) {
    checkOdd(horizontalKernel, verticalKernel)
    let edges = edgeMode.vImageFlags
    filterPlanes(into: destination) { source, target in
      withChannels(edgeMode.backgroundColor ?? (0, 0, 0, 0), of: UInt8.self) { color in
        _ = vImageSepConvolve_ARGB8888(
          source, target, nil, 0, 0, horizontalKernel, UInt32(horizontalKernel.count),
          verticalKernel, UInt32(verticalKernel.count), bias, color, edges)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func boxConvolve(
    kernelSize: vImage.Size, edgeMode: vImage.EdgeMode<Pixel_8>, destination: vImage.PixelBuffer<Format>
  ) {
    filterPlanes(into: destination) { source, target in
      _ = vImageBoxConvolve_Planar8(
        source, target, nil, 0, 0, odd(
            kernelSize.height
        ), odd(kernelSize.width), edgeMode.backgroundColor ?? 0, edgeMode.vImageFlags)
    }
  }

  public func tentConvolve(
    kernelSize: vImage.Size, edgeMode: vImage.EdgeMode<Pixel_8>, destination: vImage.PixelBuffer<Format>
  ) {
    filterPlanes(into: destination) { source, target in
      _ = vImageTentConvolve_Planar8(
        source, target, nil, 0, 0, odd(
            kernelSize.height
        ), odd(kernelSize.width), edgeMode.backgroundColor ?? 0, edgeMode.vImageFlags)
    }
  }
}

extension vImage.PixelBuffer where Format: MultiplePlanePixelFormat, Format.ComponentType == UInt8 {
  public func boxConvolve(
    kernelSize: vImage.Size, edgeMode: vImage.EdgeMode<Pixel_8>, destination: vImage.PixelBuffer<Format>
  ) {
    filterPlanes(into: destination) { source, target in
      _ = vImageBoxConvolve_Planar8(
        source, target, nil, 0, 0, odd(
            kernelSize.height
        ), odd(kernelSize.width), edgeMode.backgroundColor ?? 0, edgeMode.vImageFlags)
    }
  }

  public func tentConvolve(
    kernelSize: vImage.Size, edgeMode: vImage.EdgeMode<Pixel_8>, destination: vImage.PixelBuffer<Format>
  ) {
    filterPlanes(into: destination) { source, target in
      _ = vImageTentConvolve_Planar8(
        source, target, nil, 0, 0, odd(
            kernelSize.height
        ), odd(kernelSize.width), edgeMode.backgroundColor ?? 0, edgeMode.vImageFlags)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func boxConvolve(
    kernelSize: vImage.Size, edgeMode: vImage.EdgeMode<Pixel_8888>, destination: vImage.PixelBuffer<Format>
  ) {
    filterPlanes(into: destination) { source, target in
      withChannels(edgeMode.backgroundColor ?? (0, 0, 0, 0), of: UInt8.self) { color in
        _ = vImageBoxConvolve_ARGB8888(
          source, target, nil, 0, 0, odd(kernelSize.height), odd(kernelSize.width), color, edgeMode.vImageFlags)
      }
    }
  }

  public func boxConvolved(
    kernelSize: vImage.Size, edgeMode: vImage.EdgeMode<Pixel_8888>
  ) -> vImage.PixelBuffer<Format> {
    let result = vImage.PixelBuffer<Format>(size: size)
    boxConvolve(kernelSize: kernelSize, edgeMode: edgeMode, destination: result)
    return result
  }

  public func tentConvolve(
    kernelSize: vImage.Size, edgeMode: vImage.EdgeMode<Pixel_8888>, destination: vImage.PixelBuffer<Format>
  ) {
    filterPlanes(into: destination) { source, target in
      withChannels(edgeMode.backgroundColor ?? (0, 0, 0, 0), of: UInt8.self) { color in
        _ = vImageTentConvolve_ARGB8888(
          source, target, nil, 0, 0, odd(kernelSize.height), odd(kernelSize.width), color, edgeMode.vImageFlags)
      }
    }
  }

  public func tentConvolved(
    kernelSize: vImage.Size, edgeMode: vImage.EdgeMode<Pixel_8888>
  ) -> vImage.PixelBuffer<Format> {
    let result = vImage.PixelBuffer<Format>(size: size)
    tentConvolve(kernelSize: kernelSize, edgeMode: edgeMode, destination: result)
    return result
  }
}
