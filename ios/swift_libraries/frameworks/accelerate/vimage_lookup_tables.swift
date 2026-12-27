// Replacing pixel values through tables of up to 65536 entries
//
// Used by games that recolor palettes or apply tone curves.
// Uses the pixel buffers and the C vImage lookup calls.
//
// Main parts, in order: the shared call, 8 bit sources, float and 16 bit sources.

extension vImage.PixelBuffer {
  func throughTable<Other: PixelFormat>(
    into destination: vImage.PixelBuffer<Other>,
    _ call: (UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>) -> Void
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    var target = destination.planes[0]
    withExtendedLifetime((owners, destination.owners)) { call(&source, &target) }
  }
}

private func checkTable(_ count: Int, _ wanted: Int) {
  precondition(count == wanted, "The lookup table has the wrong number of values.")
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func applyLookup(_ lookupTable: [Pixel_8], destination: vImage.PixelBuffer<vImage.Planar8>) {
    checkTable(lookupTable.count, 256)
    throughTable(into: destination) { _ = vImageTableLookUp_Planar8($0, $1, lookupTable, 0) }
  }

  public func applyLookup(_ lookupTable: [Pixel_16U], destination: vImage.PixelBuffer<vImage.Planar16U>) {
    checkTable(lookupTable.count, 256)
    throughTable(into: destination) { _ = vImageLookupTable_Planar8toPlanar16($0, $1, lookupTable, 0) }
  }

  public func applyLookup(_ lookupTable: [Pixel_F], destination: vImage.PixelBuffer<vImage.PlanarF>) {
    checkTable(lookupTable.count, 256)
    throughTable(into: destination) { _ = vImageLookupTable_Planar8toPlanarF($0, $1, lookupTable, 0) }
  }

  public func applyLookup(_ lookupTable: [Pixel_FFFF], destination: vImage.PixelBuffer<vImage.InterleavedFx3>) {
    checkTable(lookupTable.count, 256)
    throughTable(into: destination) { _ = vImageLookupTable_Planar8toPlanar96($0, $1, lookupTable, 0) }
  }

  public func applyLookup(_ lookupTable: [Pixel_8888], destination: vImage.PixelBuffer<vImage.Interleaved8x3>) {
    checkTable(lookupTable.count, 256)
    lookupTable.withUnsafeBytes { bytes in
      let words = bytes.baseAddress!.assumingMemoryBound(to: UInt32.self)
      throughTable(into: destination) { _ = vImageLookupTable_Planar8toPlanar24($0, $1, words, 0) }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func applyLookup(
    alphaTable: [Pixel_8]?, redTable: [Pixel_8]?, greenTable: [Pixel_8]?, blueTable: [Pixel_8]?,
    destination: vImage.PixelBuffer<vImage.Interleaved8x4>
  ) {
    for table in [alphaTable, redTable, greenTable, blueTable] {
      checkTable(table?.count ?? 256, 256)
    }
    throughTable(into: destination) {
      _ = vImageTableLookUp_ARGB8888($0, $1, alphaTable, redTable, greenTable, blueTable, 0)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func applyLookup(_ lookupTable: [Pixel_8], destination: vImage.PixelBuffer<vImage.Planar8>) {
    checkTable(lookupTable.count, 4096)
    throughTable(into: destination) { _ = vImageLookupTable_PlanarFtoPlanar8($0, $1, lookupTable, 0) }
  }

  public func applyLookup(_ lookupTable: [Pixel_F], destination: vImage.PixelBuffer<vImage.PlanarF>) {
    throughTable(into: destination) {
      _ = vImageInterpolatedLookupTable_PlanarF($0, $1, lookupTable, vImagePixelCount(lookupTable.count), 1, 0, 0)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16U {
  public func applyLookup(_ lookupTable: [Pixel_16U], destination: vImage.PixelBuffer<vImage.Planar16U>) {
    checkTable(lookupTable.count, 65536)
    throughTable(into: destination) { _ = vImageLookupTable_Planar16($0, $1, lookupTable, 0) }
  }
}
