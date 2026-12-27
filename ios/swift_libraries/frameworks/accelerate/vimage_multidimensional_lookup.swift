// A lookup table with one dimension for each input channel, the usual form of a color cube.
//
// Used by games that apply color grading tables to their pictures.
// Uses the C vImage multidimensional table calls and grouped float planes.
//
// Main parts, in order: the table owner, the table, interpolation, applying it.

// C enumerations differ in width; this fills one from a number whatever its size.
func foreignValue<Value>(_ number: Int, as type: Value.Type) -> Value {
  var copy = number
  return withUnsafeBytes(of: &copy) { $0.load(as: Value.self) }
}

extension vImage {
  public struct MultidimensionalLookupTable {
    @usableFromInline internal class LookupTableReference {
      @usableFromInline final let lookupTable: vImage_MultidimensionalTable

      init(_ lookupTable: vImage_MultidimensionalTable) { self.lookupTable = lookupTable }

      deinit { _ = vImageMultidimensionalTable_Release(lookupTable) }
    }

    @usableFromInline internal var lookupTableReference: LookupTableReference!
    private let tableValues: [UInt16]
    public let entryCountPerSourceChannel: [UInt8]
    public let sourceChannelCount: Int
    public let destinationChannelCount: Int

    public init<T: AccelerateBuffer>(
      entryCountPerSourceChannel: [UInt8], destinationChannelCount: Int, data: T
    ) where T.Element == UInt16 {
      let wanted = entryCountPerSourceChannel.reduce(destinationChannelCount) { $0 * Int($1) }
      precondition(
        !entryCountPerSourceChannel.isEmpty && entryCountPerSourceChannel.allSatisfy { $0 > 0 }
          && destinationChannelCount > 0 && data.count == wanted,
        "The table has invalid dimensions or the wrong number of values.")
      self.entryCountPerSourceChannel = entryCountPerSourceChannel
      self.sourceChannelCount = entryCountPerSourceChannel.count
      self.destinationChannelCount = destinationChannelCount
      var copiedValues: [UInt16] = []
      copiedValues.reserveCapacity(wanted)
      var status: vImage_Error = 0
      let made: vImage_MultidimensionalTable? = data.withUnsafeBufferPointer { values in
        copiedValues.append(contentsOf: values)
        // Usage hint 2: the table will be used on float pixels.
        return vImageMultidimensionalTable_Create(
          values.baseAddress!, UInt32(entryCountPerSourceChannel.count), UInt32(destinationChannelCount),
          entryCountPerSourceChannel, foreignValue(2, as: vImageMDTableUsageHint.self), 0, &status)
      }
      self.tableValues = copiedValues
      if let table = made, status == 0 { lookupTableReference = LookupTableReference(table) }
    }

    public enum InterpolationMethod {
      case none
      case full
      case half

      @usableFromInline internal var vImageInterpolationMethod: vImage_InterpolationMethod {
        let number: Int
        switch self {
        case .none: number = 0
        case .full: number = 1
        case .half: number = 2
        }
        return foreignValue(number, as: vImage_InterpolationMethod.self)
      }
    }

    private func applyNearest(_ sources: [vImage_Buffer], _ destinations: [vImage_Buffer]) {
      let width = Int(sources[0].width)
      let height = Int(sources[0].height)
      guard width > 0, height > 0 else { return }
      let dimensionCounts = entryCountPerSourceChannel.map { Int($0) }
      let dimensionLimits = dimensionCounts.map { Float(max($0 - 1, 0)) }
      let scale: Float = 1.0 / 65535.0
      for y in 0..<height {
        let sourceRows = sources.map {
          $0.data.advanced(by: y * $0.rowBytes).assumingMemoryBound(to: Float.self)
        }
        let destinationRows = destinations.map {
          $0.data.advanced(by: y * $0.rowBytes).assumingMemoryBound(to: Float.self)
        }
        for x in 0..<width {
          var cell = 0
          for channel in 0..<sourceChannelCount {
            let sample = sourceRows[channel][x]
            let clamped: Float = !(sample > 0) ? 0 : (sample >= 1 ? 1 : sample)
            let count = dimensionCounts[channel]
            let coordinate = count > 1 ? Int((clamped * dimensionLimits[channel]).rounded()) : 0
            cell = cell * count + coordinate
          }
          let offset = cell * destinationChannelCount
          for channel in 0..<destinationChannelCount {
            destinationRows[channel][x] = Float(tableValues[offset + channel]) * scale
          }
        }
      }
    }

    private func run(_ sources: [vImage_Buffer], _ destinations: [vImage_Buffer], _ method: InterpolationMethod) {
      precondition(sources.count == sourceChannelCount, "There must be one source for each input channel.")
      precondition(destinations.count == destinationChannelCount, "There must be one output for each channel.")
      let width = sources[0].width
      let height = sources[0].height
      precondition(
        sources.allSatisfy { $0.width == width && $0.height == height }
          && destinations.allSatisfy { $0.width == width && $0.height == height },
        "All source and destination buffers must have the same size.")
      if method == .none {
        applyNearest(sources, destinations)
        return
      }
      guard let reference = lookupTableReference else {
        preconditionFailure("The multidimensional lookup table could not be created.")
      }
      let status = vImageMultiDimensionalInterpolatedLookupTable_PlanarF(
        sources, destinations, nil, reference.lookupTable, method.vImageInterpolationMethod, 0)
      precondition(status == 0, "The multidimensional lookup failed with vImage error \(status).")
    }

    public func apply(
      sources: [PixelBuffer<PlanarF>], destinations: [PixelBuffer<PlanarF>], interpolation: InterpolationMethod
    ) {
      withExtendedLifetime((sources, destinations)) {
        run(sources.map { $0.planes[0] }, destinations.map { $0.planes[0] }, interpolation)
      }
    }

    public func apply<SrcFormat: MultiplePlanePixelFormat, DestFormat: MultiplePlanePixelFormat>(
      source: PixelBuffer<SrcFormat>, destination: PixelBuffer<DestFormat>, interpolation: InterpolationMethod
    ) where SrcFormat.ComponentType == Float, DestFormat.ComponentType == Float {
      precondition(source.size == destination.size, "Source and destination buffer must be the same size.")
      withExtendedLifetime((source.owners, destination.owners)) {
        run(source.planes, destination.planes, interpolation)
      }
    }
  }
}
