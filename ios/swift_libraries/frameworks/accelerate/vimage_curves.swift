// Gamma curves and piecewise polynomials over every sample
//
// Used by games that convert between linear and display light.
// Uses the pixel buffers and the C vImage gamma and polynomial calls.
//
// Main parts, in order: gamma kinds, gamma on bytes, gamma on floats, two part curves, polynomials.

extension vImage {
  public enum Gamma {
    case fullPrecision(Float)
    case halfPrecision(Float)
    case fiveOverNineHalfPrecision
    case nineOverFiveHalfPrecision
    case fiveOverElevenHalfPrecision
    case elevenOverFiveHalfPrecision
    case sRGBForwardHalfPrecision
    case sRGBReverseHalfPrecision
    case elevenOverNineHalfPrecision
    case nineOverElevenHalfPrecision
    case bt709ForwardHalfPrecision
    case bt709ReverseHalfPrecision

    // The exponent and the kind number the C call takes.
    var parts: (exponent: Float, kind: Int32) {
      switch self {
      case .fullPrecision(let exponent): return (exponent, 0)
      case .halfPrecision(let exponent): return (exponent, 1)
      case .fiveOverNineHalfPrecision: return (5.0 / 9.0, 2)
      case .nineOverFiveHalfPrecision: return (9.0 / 5.0, 3)
      case .fiveOverElevenHalfPrecision: return (5.0 / 11.0, 4)
      case .elevenOverFiveHalfPrecision: return (11.0 / 5.0, 5)
      case .sRGBForwardHalfPrecision: return (2.2, 6)
      case .sRGBReverseHalfPrecision: return (1 / 2.2, 7)
      case .elevenOverNineHalfPrecision: return (11.0 / 9.0, 8)
      case .nineOverElevenHalfPrecision: return (9.0 / 11.0, 9)
      case .bt709ForwardHalfPrecision: return (1 / 0.45, 10)
      case .bt709ReverseHalfPrecision: return (0.45, 11)
      }
    }
  }
}

private func withCurve(_ gamma: vImage.Gamma, _ body: (GammaFunction) -> Void) {
  let parts = gamma.parts
  let curve: GammaFunction? = vImageCreateGammaFunction(parts.exponent, parts.kind, 0)
  guard let made = curve else { return }
  body(made)
  vImageDestroyGammaFunction(made)
}

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  // The same memory seen as one plane, one column for each sample.
  func flattened<Plane: StaticPixelFormat>(_ plane: Plane.Type) -> vImage.PixelBuffer<Plane> {
    return vImage.PixelBuffer<Plane>(planes: [samples], owners: owners)
  }
}

extension vImage.PixelBuffer where Format: StaticPixelFormat, Format.ComponentType == UInt8 {
  @usableFromInline internal func _applyGamma<DEST: StaticPixelFormat, IB: StaticPixelFormat>(
    _ gamma: vImage.Gamma, intermediateBuffer: vImage.PixelBuffer<IB>? = nil,
    destination: vImage.PixelBuffer<DEST>, widthMultiplier: Int, pixelFormat: DEST.Type
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    source.width *= vImagePixelCount(widthMultiplier)
    var target = destination.planes[0]
    target.width *= vImagePixelCount(widthMultiplier)
    let spare: vImage.PixelBuffer<vImage.PlanarF>
    if let given = intermediateBuffer {
      spare = vImage.PixelBuffer<vImage.PlanarF>(planes: [given.planes[0]], owners: given.owners)
    } else {
      spare = vImage.PixelBuffer<vImage.PlanarF>(width: width * widthMultiplier, height: height)
    }
    var between = spare.planes[0]
    between.width = source.width
    withExtendedLifetime((owners, destination.owners, spare.owners)) {
      withCurve(gamma) { curve in
        _ = vImageGamma_Planar8toPlanarF(&source, &between, curve, 0)
        _ = vImageConvert_PlanarFtoPlanar8(&between, &target, 1, 0, 0)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func applyGamma(
    _ gamma: vImage.Gamma, intermediateBuffer: vImage.PixelBuffer<vImage.PlanarF>? = nil,
    destination: vImage.PixelBuffer<vImage.Planar8>
  ) {
    _applyGamma(
      gamma, intermediateBuffer: intermediateBuffer, destination: destination, widthMultiplier: 1,
      pixelFormat: vImage.Planar8.self)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x2 {
  public func applyGamma(
    _ gamma: vImage.Gamma, intermediateBuffer: vImage.PixelBuffer<vImage.InterleavedFx2>? = nil,
    destination: vImage.PixelBuffer<vImage.Interleaved8x2>
  ) {
    _applyGamma(
      gamma, intermediateBuffer: intermediateBuffer, destination: destination, widthMultiplier: 2,
      pixelFormat: vImage.Interleaved8x2.self)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x3 {
  public func applyGamma(
    _ gamma: vImage.Gamma, intermediateBuffer: vImage.PixelBuffer<vImage.InterleavedFx3>? = nil,
    destination: vImage.PixelBuffer<vImage.Interleaved8x3>
  ) {
    _applyGamma(
      gamma, intermediateBuffer: intermediateBuffer, destination: destination, widthMultiplier: 3,
      pixelFormat: vImage.Interleaved8x3.self)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func applyGamma(
    _ gamma: vImage.Gamma, intermediateBuffer: vImage.PixelBuffer<vImage.InterleavedFx4>? = nil,
    destination: vImage.PixelBuffer<vImage.Interleaved8x4>
  ) {
    _applyGamma(
      gamma, intermediateBuffer: intermediateBuffer, destination: destination, widthMultiplier: 4,
      pixelFormat: vImage.Interleaved8x4.self)
  }
}

extension vImage.PixelBuffer where Format: StaticPixelFormat, Format.ComponentType == Float {
  @usableFromInline internal func _applyGamma<DEST: StaticPixelFormat>(
    _ gamma: vImage.Gamma, destination: vImage.PixelBuffer<DEST>, widthMultiplier: Int, pixelFormat: DEST.Type
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    source.width *= vImagePixelCount(widthMultiplier)
    var target = destination.planes[0]
    target.width *= vImagePixelCount(widthMultiplier)
    withExtendedLifetime((owners, destination.owners)) {
      withCurve(gamma) { curve in _ = vImageGamma_PlanarF(&source, &target, curve, 0) }
    }
  }

  public func applyGamma(_ gamma: vImage.Gamma, destination: vImage.PixelBuffer<Format>) {
    _applyGamma(gamma, destination: destination, widthMultiplier: Format.channelCount, pixelFormat: Format.self)
  }

  public func applyGamma(
    linearParameters: (scale: Float, bias: Float),
    exponentialParameters: (scale: Float, preBias: Float, gamma: Float, postBias: Float), boundary: Float,
    destination: vImage.PixelBuffer<Format>
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = samples
    var target = destination.samples
    let curve = [exponentialParameters.scale, exponentialParameters.preBias, exponentialParameters.postBias]
    withExtendedLifetime((owners, destination.owners)) {
      _ = vImagePiecewiseGamma_PlanarF(
        &source, &target, curve, exponentialParameters.gamma, [linearParameters.scale, linearParameters.bias],
        boundary, 0)
    }
  }
}

extension vImage.PixelBuffer where Format: StaticPixelFormat, Format.ComponentType == UInt8 {
  public func applyGamma(
    linearParameters: (scale: Float, bias: Float),
    exponentialParameters: (scale: Float, preBias: Float, gamma: Float, postBias: Float), boundary: Pixel_8,
    destination: vImage.PixelBuffer<Format>
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = samples
    var target = destination.samples
    let curve = [exponentialParameters.scale, exponentialParameters.preBias, exponentialParameters.postBias]
    withExtendedLifetime((owners, destination.owners)) {
      _ = vImagePiecewiseGamma_Planar8(
        &source, &target, curve, exponentialParameters.gamma, [linearParameters.scale, linearParameters.bias],
        boundary, 0)
    }
  }
}

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  @usableFromInline internal typealias PiecewisePolynomialFunc = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UnsafeMutablePointer<UnsafePointer<Float>?>,
    UnsafePointer<Float>, UInt32, UInt32, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal func _applyPolynomial<T: SinglePlanePixelFormat>(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<T>,
    polynomialFunc: PiecewisePolynomialFunc, widthMultiplier: Int
  ) {
    let segments = coefficientSegments.count
    precondition(segments > 0 && segments & (segments - 1) == 0, "The number of segments must be a power of 2.")
    let terms = coefficientSegments[0].count
    precondition(terms > 0 && coefficientSegments.allSatisfy { $0.count == terms }, "Segments differ in length.")
    precondition(boundaries.count == segments + 1, "There must be one more boundary than there are segments.")
    var source = planes[0]
    source.width *= vImagePixelCount(widthMultiplier)
    var target = destination.planes[0]
    target.width *= vImagePixelCount(widthMultiplier)
    let flat = coefficientSegments.flatMap { $0 }
    withExtendedLifetime((owners, destination.owners)) {
      flat.withUnsafeBufferPointer { values in
        var starts = (0 ..< segments).map { index -> UnsafePointer<Float>? in values.baseAddress! + index * terms }
        _ = polynomialFunc(
          &source, &target, &starts, boundaries, UInt32(terms - 1), UInt32(segments.trailingZeroBitCount), 0)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<vImage.PlanarF>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_Planar8toPlanarF($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x2 {
  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<vImage.InterleavedFx2>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_Planar8toPlanarF($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x3 {
  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<vImage.InterleavedFx3>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_Planar8toPlanarF($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<vImage.InterleavedFx4>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_Planar8toPlanarF($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<Format>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_PlanarF($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }

  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<vImage.Planar8>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_PlanarFtoPlanar8($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx2 {
  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<Format>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_PlanarF($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }

  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<vImage.Interleaved8x2>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_PlanarFtoPlanar8($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx3 {
  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<Format>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_PlanarF($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }

  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<vImage.Interleaved8x3>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_PlanarFtoPlanar8($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<Format>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_PlanarF($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }

  public func applyPolynomial(
    coefficientSegments: [[Float]], boundaries: [Float], destination: vImage.PixelBuffer<vImage.Interleaved8x4>
  ) {
    _applyPolynomial(
      coefficientSegments: coefficientSegments, boundaries: boundaries, destination: destination,
      polynomialFunc: { vImagePiecewisePolynomial_PlanarFtoPlanar8($0, $1, $2, $3, $4, $5, $6) },
      widthMultiplier: Format.channelCount)
  }
}
