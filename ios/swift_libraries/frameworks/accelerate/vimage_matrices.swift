// Mixing channels with a matrix, one output channel from several input channels
//
// Used by games that convert to grayscale, tint, or change color spaces.
// Uses the pixel buffers and the C vImage matrix calls.
//
// Main parts, in order: plane pointers, grouped planes, one plane, four channel pixels.

import simd

// C takes a list of pointers to buffers; the copies live as long as the call.
func withBufferPointers<Result>(
  _ buffers: [vImage_Buffer], _ body: (inout [UnsafePointer<vImage_Buffer>?]) -> Result
) -> Result {
  var copies = buffers
  return copies.withUnsafeMutableBufferPointer { base in
    var pointers = (0 ..< base.count).map { index -> UnsafePointer<vImage_Buffer>? in
      return UnsafePointer(base.baseAddress! + index)
    }
    return body(&pointers)
  }
}

private func smallWhole(_ values: [Int]) -> [Int16] {
  return values.map { value in
    precondition(value >= Int(Int16.min) && value <= Int(Int16.max), "The value does not fit in 16 bits.")
    return Int16(value)
  }
}

extension vImage.PixelBuffer where Format: MultiplePlanePixelFormat, Format.ComponentType == UInt8 {
  public func multiply<Matrix: AccelerateBuffer, DestFormat: MultiplePlanePixelFormat>(
    by matrix: Matrix, divisor: Int, preBias: [Int], postBias: [Int], destination: vImage.PixelBuffer<DestFormat>
  ) where Matrix.Element == Int, DestFormat.ComponentType == UInt8 {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    precondition(matrix.count == Format.planeCount * DestFormat.planeCount, "The matrix has the wrong size.")
    precondition(preBias.count == Format.planeCount, "There must be one pre bias for each source plane.")
    precondition(postBias.count == DestFormat.planeCount, "There must be one post bias for each output plane.")
    let values = matrix.withUnsafeBufferPointer { Array($0) }
    withExtendedLifetime((owners, destination.owners)) {
      withBufferPointers(planes) { sources in
        withBufferPointers(destination.planes) { targets in
          _ = vImageMatrixMultiply_Planar8(
            &sources, &targets, UInt32(Format.planeCount), UInt32(DestFormat.planeCount), smallWhole(values),
            Int32(divisor), smallWhole(preBias), postBias.map { Int32($0) }, 0)
        }
      }
    }
  }
}

extension vImage.PixelBuffer where Format: MultiplePlanePixelFormat, Format.ComponentType == Float {
  public func multiply<Matrix: AccelerateBuffer, DestFormat: MultiplePlanePixelFormat>(
    by matrix: Matrix, preBias: [Float], postBias: [Float], destination: vImage.PixelBuffer<DestFormat>
  ) where Matrix.Element == Float, DestFormat.ComponentType == Float {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    precondition(matrix.count == Format.planeCount * DestFormat.planeCount, "The matrix has the wrong size.")
    precondition(preBias.count == Format.planeCount, "There must be one pre bias for each source plane.")
    precondition(postBias.count == DestFormat.planeCount, "There must be one post bias for each output plane.")
    let values = matrix.withUnsafeBufferPointer { Array($0) }
    withExtendedLifetime((owners, destination.owners)) {
      withBufferPointers(planes) { sources in
        withBufferPointers(destination.planes) { targets in
          _ = vImageMatrixMultiply_PlanarF(
            &sources, &targets, UInt32(Format.planeCount), UInt32(DestFormat.planeCount), values,
            preBias, postBias, 0)
        }
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func multiply(
    by factor: Int, divisor: Int, preBias: Int, postBias: Int, destination: vImage.PixelBuffer<vImage.Planar8>
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var before = smallWhole([preBias])
    var after = [Int32(postBias)]
    withExtendedLifetime((owners, destination.owners)) {
      withBufferPointers(planes) { sources in
        withBufferPointers(destination.planes) { targets in
          _ = vImageMatrixMultiply_Planar8(
            &sources, &targets, 1, 1, smallWhole([factor]), Int32(divisor), &before, &after, 0)
        }
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func multiply(
    by factor: Float, preBias: Float, postBias: Float, destination: vImage.PixelBuffer<vImage.PlanarF>
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var matrix = [factor]
    var before = [preBias]
    var after = [postBias]
    withExtendedLifetime((owners, destination.owners)) {
      withBufferPointers(planes) { sources in
        withBufferPointers(destination.planes) { targets in
          _ = vImageMatrixMultiply_PlanarF(&sources, &targets, 1, 1, &matrix, &before, &after, 0)
        }
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func multiply(
    by matrix: (Int, Int, Int, Int), divisor: Int, preBias: (Int, Int, Int, Int), postBias: Int,
    destination: vImage.PixelBuffer<vImage.Planar8>
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    var target = destination.planes[0]
    withExtendedLifetime((owners, destination.owners)) {
      _ = vImageMatrixMultiply_ARGB8888ToPlanar8(
        &source, &target, smallWhole([matrix.0, matrix.1, matrix.2, matrix.3]), Int32(divisor),
        smallWhole([preBias.0, preBias.1, preBias.2, preBias.3]), Int32(postBias), 0)
    }
  }

  public func multiply<Matrix: AccelerateBuffer>(
    by matrix: Matrix, divisor: Int, preBias: (Int, Int, Int, Int), postBias: (Int, Int, Int, Int),
    destination: vImage.PixelBuffer<vImage.Interleaved8x4>
  ) where Matrix.Element == Int {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    precondition(matrix.count == 16, "The matrix must have 4 rows and 4 columns.")
    let values = matrix.withUnsafeBufferPointer { Array($0) }
    let after = [postBias.0, postBias.1, postBias.2, postBias.3].map { Int32($0) }
    var source = planes[0]
    var target = destination.planes[0]
    withExtendedLifetime((owners, destination.owners)) {
      _ = vImageMatrixMultiply_ARGB8888(
        &source, &target, smallWhole(
            values
        ), Int32(divisor), smallWhole([preBias.0, preBias.1, preBias.2, preBias.3]), after, 0)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func multiply(
    by matrix: (Float, Float, Float, Float), preBias: (Float, Float, Float, Float), postBias: Float,
    destination: vImage.PixelBuffer<vImage.PlanarF>
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    var target = destination.planes[0]
    withExtendedLifetime((owners, destination.owners)) {
      _ = vImageMatrixMultiply_ARGBFFFFToPlanarF(
        &source, &target, [matrix.0, matrix.1, matrix.2, matrix.3],
        [preBias.0, preBias.1, preBias.2, preBias.3], postBias, 0)
    }
  }

  public func multiply<Matrix: AccelerateBuffer>(
    by matrix: Matrix, preBias: (Float, Float, Float, Float), postBias: (Float, Float, Float, Float),
    destination: vImage.PixelBuffer<vImage.InterleavedFx4>
  ) where Matrix.Element == Float {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    precondition(matrix.count == 16, "The matrix must have 4 rows and 4 columns.")
    let values = matrix.withUnsafeBufferPointer { Array($0) }
    var source = planes[0]
    var target = destination.planes[0]
    withExtendedLifetime((owners, destination.owners)) {
      _ = vImageMatrixMultiply_ARGBFFFF(
        &source, &target, values, [preBias.0, preBias.1, preBias.2, preBias.3],
        [postBias.0, postBias.1, postBias.2, postBias.3], 0)
    }
  }

  // The pixel is a row vector multiplied by the matrix.
  public func multiply(
    by matrix: simd_float4x4, preBias: (Float, Float, Float, Float), postBias: (Float, Float, Float, Float),
    destination: vImage.PixelBuffer<vImage.InterleavedFx4>
  ) {
    let rows = matrix.transpose.columns
    let values = [rows.0, rows.1, rows.2, rows.3].flatMap { [$0.x, $0.y, $0.z, $0.w] }
    multiply(by: values, preBias: preBias, postBias: postBias, destination: destination)
  }
}
