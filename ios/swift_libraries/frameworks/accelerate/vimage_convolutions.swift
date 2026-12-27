// Convolutions with a two dimensional kernel
//
// Used by games that sharpen, emboss or find edges with their own kernels.
// Uses the pixel buffers, the kernels and the C vImage convolution calls.
//
// Main parts, in order: the helper, float wrappers, byte pixels, float and half pixels, four kernels.

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  @usableFromInline internal typealias ConvolveFunc<K, BIAS_DIVISOR, BG> = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UnsafeMutableRawPointer?, vImagePixelCount,
    vImagePixelCount, UnsafePointer<K>?, UInt32, UInt32, BIAS_DIVISOR, BG, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal typealias ConvolveWithBiasFunc<K, BIAS_DIVISOR, BG> = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UnsafeMutableRawPointer?, vImagePixelCount,
    vImagePixelCount, UnsafePointer<K>?, UInt32, UInt32, BIAS_DIVISOR, BIAS_DIVISOR, BG, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal func _convolve<T: StaticPixelFormat, K, BIAS_DIVISOR, BG>(
    kernel: vImage.ConvolutionKernel2D<K>, divisor: BIAS_DIVISOR, bias: BIAS_DIVISOR? = nil, backgroundColor: BG,
    flags: vImage_Flags, destination: vImage.PixelBuffer<T>, convolveFunc: ConvolveFunc<K, BIAS_DIVISOR, BG>,
    convolveWithBiasFunc: ConvolveWithBiasFunc<K, BIAS_DIVISOR, BG>
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    var target = destination.planes[0]
    precondition(pixelData(source) != pixelData(target), "Source and destination must be different memory.")
    let rows = UInt32(kernel.height)
    let columns = UInt32(kernel.width)
    precondition(rows & 1 == 1 && columns & 1 == 1, "Both sides of the kernel must be odd.")
    withExtendedLifetime((owners, destination.owners)) {
      if let added = bias {
        _ = convolveWithBiasFunc(
          &source, &target, nil, 0, 0, kernel.values, rows, columns, divisor, added, backgroundColor, flags)
      } else {
        _ = convolveFunc(&source, &target, nil, 0, 0, kernel.values, rows, columns, divisor, backgroundColor, flags)
      }
    }
  }
}

// The float calls take no divisor; these give them the shape of the whole number calls.
extension vImage.PixelBuffer where Format.ComponentType == Float {
  @usableFromInline internal func vImageConvolve_ARGBFFFF_wrapper(
    _ src: UnsafePointer<vImage_Buffer>, _ dest: UnsafePointer<vImage_Buffer>,
    _ tempBuffer: UnsafeMutableRawPointer!, _ srcOffsetToROI_X: vImagePixelCount,
    _ srcOffsetToROI_Y: vImagePixelCount, _ kernel: UnsafePointer<Float>!, _ kernel_height: UInt32,
    _ kernel_width: UInt32, unusedDivisor: Float, 
    _ backgroundColor: UnsafePointer<Float>!, _ flags: vImage_Flags
  ) -> vImage_Error {
    return vImageConvolve_ARGBFFFF(
      src, dest, tempBuffer, srcOffsetToROI_X, srcOffsetToROI_Y, kernel, kernel_height, kernel_width,
      UnsafeMutablePointer(mutating: backgroundColor), flags)
  }

  @usableFromInline internal func vImageConvolveWithBias_ARGBFFFF_wrapper(
    _ src: UnsafePointer<vImage_Buffer>, _ dest: UnsafePointer<vImage_Buffer>,
    _ tempBuffer: UnsafeMutableRawPointer!, _ srcOffsetToROI_X: vImagePixelCount,
    _ srcOffsetToROI_Y: vImagePixelCount, _ kernel: UnsafePointer<Float>!, _ kernel_height: UInt32,
    _ kernel_width: UInt32, unusedDivisor: Float, _ bias: Float, 
    _ backgroundColor: UnsafePointer<Float>!, _ flags: vImage_Flags
  ) -> vImage_Error {
    return vImageConvolveWithBias_ARGBFFFF(
      src, dest, tempBuffer, srcOffsetToROI_X, srcOffsetToROI_Y, kernel, kernel_height, kernel_width,
      bias, UnsafeMutablePointer(mutating: backgroundColor), flags)
  }

  @usableFromInline internal func vImageConvolve_PlanarF_wrapper(
    _ src: UnsafePointer<vImage_Buffer>, _ dest: UnsafePointer<vImage_Buffer>,
    _ tempBuffer: UnsafeMutableRawPointer!, _ srcOffsetToROI_X: vImagePixelCount,
    _ srcOffsetToROI_Y: vImagePixelCount, _ kernel: UnsafePointer<Float>!, _ kernel_height: UInt32,
    _ kernel_width: UInt32, unusedDivisor: Float, 
    _ backgroundColor: Float!, _ flags: vImage_Flags
  ) -> vImage_Error {
    return vImageConvolve_PlanarF(
      src, dest, tempBuffer, srcOffsetToROI_X, srcOffsetToROI_Y, kernel, kernel_height, kernel_width,
      backgroundColor, flags)
  }

  @usableFromInline internal func vImageConvolveWithBias_PlanarF_wrapper(
    _ src: UnsafePointer<vImage_Buffer>, _ dest: UnsafePointer<vImage_Buffer>,
    _ tempBuffer: UnsafeMutableRawPointer!, _ srcOffsetToROI_X: vImagePixelCount,
    _ srcOffsetToROI_Y: vImagePixelCount, _ kernel: UnsafePointer<Float>!, _ kernel_height: UInt32,
    _ kernel_width: UInt32, unusedDivisor: Float, _ bias: Float, 
    _ backgroundColor: Float!, _ flags: vImage_Flags
  ) -> vImage_Error {
    return vImageConvolveWithBias_PlanarF(
      src, dest, tempBuffer, srcOffsetToROI_X, srcOffsetToROI_Y, kernel, kernel_height, kernel_width,
      bias, backgroundColor, flags)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func convolve(
    with kernel: vImage.ConvolutionKernel2D<Int16>, divisor: Int32?, bias: Int32? = nil,
    edgeMode: vImage.EdgeMode<Pixel_8888>, destination: vImage.PixelBuffer<Format>
  ) {
    let sum = kernel.values.reduce(Int32(0)) { $0 + Int32($1) }
    let whole = divisor ?? (sum == 0 ? 1 : sum)
    let edges = edgeMode.vImageFlags
    let rows = UInt32(kernel.height)
    let columns = UInt32(kernel.width)
    filterPlanes(into: destination) { source, target in
      withChannels(edgeMode.backgroundColor ?? (0, 0, 0, 0), of: UInt8.self) { color in
        if let added = bias {
          _ = vImageConvolveWithBias_ARGB8888(
            source, target, nil, 0, 0, kernel.values, rows, columns, whole, added, color, edges)
        } else {
          _ = vImageConvolve_ARGB8888(
            source, target, nil, 0, 0, kernel.values, rows, columns, whole, color, edges)
        }
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func convolve(
    with kernel: vImage.ConvolutionKernel2D<Int16>, divisor: Int32?, bias: Int32? = nil,
    edgeMode: vImage.EdgeMode<Pixel_8>, destination: vImage.PixelBuffer<Format>
  ) {
    let sum = kernel.values.reduce(Int32(0)) { $0 + Int32($1) }
    let whole = divisor ?? (sum == 0 ? 1 : sum)
    let edges = edgeMode.vImageFlags
    let rows = UInt32(kernel.height)
    let columns = UInt32(kernel.width)
    filterPlanes(into: destination) { source, target in
      let outside = edgeMode.backgroundColor ?? 0
      if let added = bias {
        _ = vImageConvolveWithBias_Planar8(
          source, target, nil, 0, 0, kernel.values, rows, columns, whole, added, outside, edges)
      } else {
        _ = vImageConvolve_Planar8(
          source, target, nil, 0, 0, kernel.values, rows, columns, whole, outside, edges)
      }
    }
  }
}

extension vImage.PixelBuffer where Format: MultiplePlanePixelFormat, Format.ComponentType == UInt8 {
  public func convolve(
    with kernel: vImage.ConvolutionKernel2D<Int16>, divisor: Int32?, bias: Int32? = nil,
    edgeMode: vImage.EdgeMode<Pixel_8>, destination: vImage.PixelBuffer<Format>
  ) {
    let sum = kernel.values.reduce(Int32(0)) { $0 + Int32($1) }
    let whole = divisor ?? (sum == 0 ? 1 : sum)
    let edges = edgeMode.vImageFlags
    let rows = UInt32(kernel.height)
    let columns = UInt32(kernel.width)
    filterPlanes(into: destination) { source, target in
      let outside = edgeMode.backgroundColor ?? 0
      if let added = bias {
        _ = vImageConvolveWithBias_Planar8(
          source, target, nil, 0, 0, kernel.values, rows, columns, whole, added, outside, edges)
      } else {
        _ = vImageConvolve_Planar8(
          source, target, nil, 0, 0, kernel.values, rows, columns, whole, outside, edges)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func convolve(
    with kernel: vImage.ConvolutionKernel2D<Float>, bias: Float? = nil, edgeMode: vImage.EdgeMode<Pixel_8888>,
    destination: vImage.PixelBuffer<Format>
  ) {
    filterPlanes(into: destination) { source, target in
      withChannels(edgeMode.backgroundColor ?? (0, 0, 0, 0), of: UInt8.self) { color in
        _ = vImageConvolveFloatKernel_ARGB8888(
          source, target, nil, 0, 0, kernel.values, UInt32(kernel.height), UInt32(kernel.width), bias ?? 0, color,
          edgeMode.vImageFlags)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func convolve(
    with kernel: vImage.ConvolutionKernel2D<Float>, bias: Float? = nil, edgeMode: vImage.EdgeMode<Pixel_FFFF>,
    destination: vImage.PixelBuffer<Format>
  ) {
    let rows = UInt32(kernel.height)
    let columns = UInt32(kernel.width)
    let flags = edgeMode.vImageFlags
    filterPlanes(into: destination) { source, target in
      withChannels(edgeMode.backgroundColor ?? (0, 0, 0, 0), of: Float.self) { color in
        if let added = bias {
          _ = vImageConvolveWithBias_ARGBFFFF(
            source, target, nil, 0, 0, kernel.values, rows, columns, added, color, flags)
        } else {
          _ = vImageConvolve_ARGBFFFF(source, target, nil, 0, 0, kernel.values, rows, columns, color, flags)
        }
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func convolve(
    with kernel: vImage.ConvolutionKernel2D<Float>, bias: Float? = nil, edgeMode: vImage.EdgeMode<Pixel_F>,
    destination: vImage.PixelBuffer<Format>
  ) {
    let rows = UInt32(kernel.height)
    let columns = UInt32(kernel.width)
    let flags = edgeMode.vImageFlags
    filterPlanes(into: destination) { source, target in
      let outside = edgeMode.backgroundColor ?? 0
      if let added = bias {
        _ = vImageConvolveWithBias_PlanarF(
          source, target, nil, 0, 0, kernel.values, rows, columns, added, edgeMode.backgroundColor ?? Pixel_F(
              0
          ), flags)
      } else {
        _ = vImageConvolve_PlanarF(
            source, target, nil, 0, 0, kernel.values, rows, columns, edgeMode.backgroundColor ?? Pixel_F(0), flags
        )
      }
    }
  }
}

extension vImage.PixelBuffer where Format: MultiplePlanePixelFormat, Format.ComponentType == Float {
  public func convolve(
    with kernel: vImage.ConvolutionKernel2D<Float>, bias: Float? = nil, edgeMode: vImage.EdgeMode<Pixel_F>,
    destination: vImage.PixelBuffer<Format>
  ) {
    let rows = UInt32(kernel.height)
    let columns = UInt32(kernel.width)
    let flags = edgeMode.vImageFlags
    filterPlanes(into: destination) { source, target in
      let outside = edgeMode.backgroundColor ?? 0
      if let added = bias {
        _ = vImageConvolveWithBias_PlanarF(
          source, target, nil, 0, 0, kernel.values, rows, columns, added, edgeMode.backgroundColor ?? Pixel_F(
              0
          ), flags)
      } else {
        _ = vImageConvolve_PlanarF(
            source, target, nil, 0, 0, kernel.values, rows, columns, edgeMode.backgroundColor ?? Pixel_F(0), flags
        )
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx4 {
  public func convolve(
    with kernel: vImage.ConvolutionKernel2D<Float>, bias: Float? = nil, edgeMode: vImage.EdgeMode<Pixel_ARGB_16F>,
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) {
    let rows = UInt32(kernel.height)
    let columns = UInt32(kernel.width)
    let flags = edgeMode.vImageFlags | accumulatorFlags(useFloat16Accumulator)
    filterPlanes(into: destination) { source, target in
      withChannels(edgeMode.backgroundColor ?? (0, 0, 0, 0), of: Pixel_16F.self) { color in
        if let added = bias {
          _ = vImageConvolveWithBias_ARGB16F(
            source, target, nil, 0, 0, kernel.values, rows, columns, added, color, flags)
        } else {
          _ = vImageConvolve_ARGB16F(source, target, nil, 0, 0, kernel.values, rows, columns, color, flags)
        }
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16F {
  public func convolve(
    with kernel: vImage.ConvolutionKernel2D<Float>, bias: Float? = nil, edgeMode: vImage.EdgeMode<Pixel_16F>,
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) {
    let rows = UInt32(kernel.height)
    let columns = UInt32(kernel.width)
    let flags = edgeMode.vImageFlags | accumulatorFlags(useFloat16Accumulator)
    filterPlanes(into: destination) { source, target in
      let outside = edgeMode.backgroundColor ?? 0
      if let added = bias {
        _ = vImageConvolveWithBias_Planar16F(
          source, target, nil, 0, 0, kernel.values, rows, columns, added, edgeMode.backgroundColor ?? Pixel_16F(
              0
          ), flags)
      } else {
        _ = vImageConvolve_Planar16F(
            source, target, nil, 0, 0, kernel.values, rows, columns, edgeMode.backgroundColor ?? Pixel_16F(0), flags
        )
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  // One kernel for each channel.
  public func convolve(
    with kernels: (
      vImage.ConvolutionKernel2D<Int16>, vImage.ConvolutionKernel2D<Int16>, vImage.ConvolutionKernel2D<Int16>,
      vImage.ConvolutionKernel2D<Int16>
    ),
    divisors: (Int32, Int32, Int32, Int32)?, biases: (Int32, Int32, Int32, Int32) = (0, 0, 0, 0),
    edgeMode: vImage.EdgeMode<Pixel_8888>, destination: vImage.PixelBuffer<Format>
  ) {
    let all = [kernels.0, kernels.1, kernels.2, kernels.3]
    precondition(
      all.allSatisfy { $0.width == all[0].width && $0.height == all[0].height }, "The kernels differ in size.")
    let given = divisors.map { [$0.0, $0.1, $0.2, $0.3] }
    let whole = given ?? all.map { kernel in
      let sum = kernel.values.reduce(Int32(0)) { $0 + Int32($1) }
      return sum == 0 ? 1 : sum
    }
    let added = [biases.0, biases.1, biases.2, biases.3]
    let joined = all.flatMap { $0.values }
    let each = all[0].values.count
    filterPlanes(into: destination) { source, target in
      joined.withUnsafeBufferPointer { values in
        var starts = (0 ..< 4).map { index -> UnsafePointer<Int16>? in values.baseAddress! + index * each }
        withChannels(edgeMode.backgroundColor ?? (0, 0, 0, 0), of: UInt8.self) { color in
          _ = vImageConvolveMultiKernel_ARGB8888(
            source, target, nil, 0, 0, &starts, UInt32(all[0].height), UInt32(all[0].width), whole, added, color,
            edgeMode.vImageFlags)
        }
      }
    }
  }
}
