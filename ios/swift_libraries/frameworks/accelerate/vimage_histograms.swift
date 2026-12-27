// Counting how often each value appears, and reshaping pictures to even out or match those counts.
//
// Used by games that adjust brightness and contrast of textures or camera frames.
// Uses the pixel buffers and the C vImage histogram calls.
//
// Main parts, in order: result shapes, planes, grouped planes, four channel pictures.

private let levels = 256

private func emptyCounts(_ bins: Int) -> [vImagePixelCount] {
  return [vImagePixelCount](repeating: 0, count: bins)
}

extension vImage.PixelBuffer {
  // Each plane is read and the matching plane of the destination written.
  func eachPlane(
    into destination: vImage.PixelBuffer<Format>,
    _ call: (Int, UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>) -> Void
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    withExtendedLifetime((owners, destination.owners)) {
      for index in planes.indices {
        var source = planes[index]
        var target = destination.planes[index]
        call(index, &source, &target)
      }
    }
  }

  // Four counts at once, one for each channel of an interleaved picture.
  func fourCounts(
    _ bins: Int,
    _ call: (UnsafePointer<vImage_Buffer>, inout [UnsafeMutablePointer<vImagePixelCount>?]) -> Void
  ) -> [[vImagePixelCount]] {
    var counts = emptyCounts(bins * 4)
    var source = planes[0]
    withExtendedLifetime(owners) {
      counts.withUnsafeMutableBufferPointer { all in
        var starts = (0 ..< 4).map { index -> UnsafeMutablePointer<vImagePixelCount>? in
          return all.baseAddress! + index * bins
        }
        call(&source, &starts)
      }
    }
    return (0 ..< 4).map { Array(counts[$0 * bins ..< ($0 + 1) * bins]) }
  }

  func matchFour(
    _ histogram: [[vImagePixelCount]], into destination: vImage.PixelBuffer<Format>,
    _ call: (
      UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>,
      inout [UnsafePointer<vImagePixelCount>?]
    ) -> Void
  ) {
    let bins = histogram[0].count
    precondition(histogram.allSatisfy { $0.count == bins }, "All histograms must have the same bin count.")
    let joined = histogram.flatMap { $0 }
    joined.withUnsafeBufferPointer { all in
      var starts = (0 ..< 4).map { index -> UnsafePointer<vImagePixelCount>? in all.baseAddress! + index * bins }
      eachPlane(into: destination) { _, source, target in call(source, target, &starts) }
    }
  }
}

extension vImage.PixelBuffer where Format.ComponentType == UInt8 {
  public typealias Histogram888 = ([vImagePixelCount], [vImagePixelCount], [vImagePixelCount])
  public typealias Histogram8888 = ([vImagePixelCount], [vImagePixelCount], [vImagePixelCount], [vImagePixelCount])
}

extension vImage.PixelBuffer where Format.ComponentType == Float {
  public typealias HistogramFFF = (
    binCount: Int, [vImagePixelCount], [vImagePixelCount], [vImagePixelCount]
  )
  public typealias HistogramFFFF = (
    binCount: Int, [vImagePixelCount], [vImagePixelCount], [vImagePixelCount], [vImagePixelCount]
  )
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func equalizeHistogram(destination: vImage.PixelBuffer<vImage.Planar8>) {
    eachPlane(into: destination) { _, source, target in _ = vImageEqualization_Planar8(source, target, 0) }
  }

  public func contrastStretch(destination: vImage.PixelBuffer<vImage.Planar8>) {
    eachPlane(into: destination) { _, source, target in _ = vImageContrastStretch_Planar8(source, target, 0) }
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func equalizeHistogram(binCount: Int, destination: vImage.PixelBuffer<vImage.PlanarF>) {
    eachPlane(into: destination) { _, source, target in
      _ = vImageEqualization_PlanarF(source, target, nil, UInt32(binCount), 0, 1, 0)
    }
  }

  public func contrastStretch(binCount: Int, destination: vImage.PixelBuffer<vImage.PlanarF>) {
    eachPlane(into: destination) { _, source, target in
      _ = vImageContrastStretch_PlanarF(source, target, nil, UInt32(binCount), 0, 1, 0)
    }
  }
}

extension vImage.PixelBuffer where Format: MultiplePlanePixelFormat, Format.ComponentType == UInt8 {
  public func equalizeHistogram(destination: vImage.PixelBuffer<Format>) {
    eachPlane(into: destination) { _, source, target in _ = vImageEqualization_Planar8(source, target, 0) }
  }

  public func contrastStretch(destination: vImage.PixelBuffer<Format>) {
    eachPlane(into: destination) { _, source, target in _ = vImageContrastStretch_Planar8(source, target, 0) }
  }

  @usableFromInline internal func _calculateHistogram() -> [[vImagePixelCount]] {
    return withExtendedLifetime(owners) {
      planes.map { plane in
        var source = plane
        var counts = emptyCounts(levels)
        _ = vImageHistogramCalculation_Planar8(&source, &counts, 0)
        return counts
      }
    }
  }

  @usableFromInline internal func _specifyHistogram(
    _ histogram: [[vImagePixelCount]], destination: vImage.PixelBuffer<Format>
  ) {
    precondition(histogram.count == planes.count, "There must be one histogram for each plane.")
    eachPlane(into: destination) { index, source, target in
      _ = vImageHistogramSpecification_Planar8(source, target, histogram[index], 0)
    }
  }
}

extension vImage.PixelBuffer where Format: MultiplePlanePixelFormat, Format.ComponentType == Float {
  public func equalizeHistogram(binCount: Int, destination: vImage.PixelBuffer<Format>) {
    eachPlane(into: destination) { _, source, target in
      _ = vImageEqualization_PlanarF(source, target, nil, UInt32(binCount), 0, 1, 0)
    }
  }

  public func contrastStretch(binCount: Int, destination: vImage.PixelBuffer<Format>) {
    eachPlane(into: destination) { _, source, target in
      _ = vImageContrastStretch_PlanarF(source, target, nil, UInt32(binCount), 0, 1, 0)
    }
  }

  @usableFromInline internal func _calculateHistogram(binCount: Int) -> [[vImagePixelCount]] {
    return withExtendedLifetime(owners) {
      planes.map { plane in
        var source = plane
        var counts = emptyCounts(binCount)
        _ = vImageHistogramCalculation_PlanarF(&source, &counts, UInt32(binCount), 0, 1, 0)
        return counts
      }
    }
  }

  @usableFromInline internal func _specifyHistogram(
    _ histogram: [[vImagePixelCount]], binCount: Int, destination: vImage.PixelBuffer<Format>
  ) {
    precondition(histogram.count == planes.count, "There must be one histogram for each plane.")
    eachPlane(into: destination) { index, source, target in
      _ = vImageHistogramSpecification_PlanarF(
        source, target, nil, histogram[index], UInt32(binCount), 0, 1, 0)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8x3 {
  public func histogram() -> Histogram888 {
    let counts = _calculateHistogram()
    return (counts[0], counts[1], counts[2])
  }

  public func specifyHistogram(_ histogram: Histogram888, destination: vImage.PixelBuffer<Format>) {
    _specifyHistogram([histogram.0, histogram.1, histogram.2], destination: destination)
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8x4 {
  public func histogram() -> Histogram8888 {
    let counts = _calculateHistogram()
    return (counts[0], counts[1], counts[2], counts[3])
  }

  public func specifyHistogram(_ histogram: Histogram8888, destination: vImage.PixelBuffer<Format>) {
    _specifyHistogram([histogram.0, histogram.1, histogram.2, histogram.3], destination: destination)
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarFx3 {
  public func histogram(binCount: Int) -> HistogramFFF {
    let counts = _calculateHistogram(binCount: binCount)
    return (binCount: binCount, counts[0], counts[1], counts[2])
  }

  public func specifyHistogram(_ histogram: HistogramFFF, destination: vImage.PixelBuffer<Format>) {
    _specifyHistogram(
      [histogram.1, histogram.2, histogram.3], binCount: histogram.binCount, destination: destination)
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarFx4 {
  public func histogram(binCount: Int) -> HistogramFFFF {
    let counts = _calculateHistogram(binCount: binCount)
    return (binCount: binCount, counts[0], counts[1], counts[2], counts[3])
  }

  public func specifyHistogram(_ histogram: HistogramFFFF, destination: vImage.PixelBuffer<Format>) {
    _specifyHistogram(
      [histogram.1, histogram.2, histogram.3, histogram.4], binCount: histogram.binCount,
      destination: destination)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func histogram() -> Histogram8888 {
    let counts = fourCounts(levels) { source, starts in
      _ = vImageHistogramCalculation_ARGB8888(source, &starts, 0)
    }
    return (counts[0], counts[1], counts[2], counts[3])
  }

  public func specifyHistogram(_ histogram: Histogram8888, destination: vImage.PixelBuffer<Format>) {
    matchFour([histogram.0, histogram.1, histogram.2, histogram.3], into: destination) { source, target, starts in
      _ = vImageHistogramSpecification_ARGB8888(source, target, &starts, 0)
    }
  }

  public func equalizeHistogram(destination: vImage.PixelBuffer<Format>) {
    eachPlane(into: destination) { _, source, target in _ = vImageEqualization_ARGB8888(source, target, 0) }
  }

  public func contrastStretch(destination: vImage.PixelBuffer<vImage.Interleaved8x4>) {
    eachPlane(into: destination) { _, source, target in _ = vImageContrastStretch_ARGB8888(source, target, 0) }
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func histogram(binCount: Int) -> HistogramFFFF {
    let counts = fourCounts(binCount) { source, starts in
      _ = vImageHistogramCalculation_ARGBFFFF(source, &starts, UInt32(binCount), 0, 1, 0)
    }
    return (binCount: binCount, counts[0], counts[1], counts[2], counts[3])
  }

  public func specifyHistogram(_ histogram: HistogramFFFF, destination: vImage.PixelBuffer<Format>) {
    let wanted = [histogram.1, histogram.2, histogram.3, histogram.4]
    matchFour(wanted, into: destination) { source, target, starts in
      _ = vImageHistogramSpecification_ARGBFFFF(
        source, target, nil, &starts, UInt32(histogram.binCount), 0, 1, 0)
    }
  }

  public func equalizeHistogram(binCount: Int, destination: vImage.PixelBuffer<vImage.InterleavedFx4>) {
    eachPlane(into: destination) { _, source, target in
      _ = vImageEqualization_ARGBFFFF(source, target, nil, UInt32(binCount), 0, 1, 0)
    }
  }

  public func contrastStretch(binCount: Int, destination: vImage.PixelBuffer<vImage.InterleavedFx4>) {
    eachPlane(into: destination) { _, source, target in
      _ = vImageContrastStretch_ARGBFFFF(source, target, nil, UInt32(binCount), 0, 1, 0)
    }
  }
}
