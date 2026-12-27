// Layers that change the shape of their input: padding, dropout, resizing and cutting out regions.
//
// Used by games that run neural networks.
// Uses the index math, the layer base class and array descriptors.
//
// Main parts, in order: weighted copies, padding, dropout, resizing, cropping.

import Foundation

// For every output value, the input values it is made of and how much of each.
typealias WeightedPicks = [[(place: Int, share: Double)]]

func mixed(_ values: [Double], _ picks: WeightedPicks, otherwise: Double = 0) -> [Double] {
  return picks.map { pick in
    pick.isEmpty ? otherwise : pick.reduce(0) { $0 + values[$1.place] * $1.share }
  }
}

func mixedBack(_ changes: [Double], _ picks: WeightedPicks, count: Int) -> [Double] {
  var result = [Double](repeating: 0, count: count)
  for (change, pick) in zip(changes, picks) {
    for part in pick { result[part.place] += change * part.share }
  }
  return result
}

// The two neighbours of a position on one axis; positions outside answer nothing when not held inside.
private func neighbours(
  _ position: Double, length: Int, nearest: Bool, holdInside: Bool
) -> [(place: Int, share: Double)] {
  if !holdInside && (position < 0 || position > Double(length - 1)) { return [] }
  let held = min(max(position, 0), Double(length - 1))
  if nearest { return [(Int(held.rounded()), 1)] }
  let low = Int(held.rounded(.down))
  let part = held - Double(low)
  return part == 0 ? [(low, 1)] : [(low, 1 - part), (low + 1, part)]
}

// Picks for a plane resize, repeated over every channel.
private func planePicks(
  from: (width: Int, height: Int, channels: Int), across: [[(place: Int, share: Double)]],
  down: [[(place: Int, share: Double)]]
) -> WeightedPicks {
  var picks: WeightedPicks = []
  for channel in 0 ..< from.channels {
    for row in down {
      for column in across {
        var pick: [(place: Int, share: Double)] = []
        for vertical in row {
          for horizontal in column {
            let place = horizontal.place + from.width * (vertical.place + from.height * channel)
            pick.append((place, horizontal.share * vertical.share))
          }
        }
        picks.append(pick)
      }
    }
  }
  return picks
}

extension BNNS {
  public enum PaddingMode {
    case constantBitPattern(UInt32)
    case constantScalar(Float)
    case reflect
    case symmetric

    public var bnnsPaddingMode: BNNSPaddingMode {
      let number: Int
      switch self {
      case .constantBitPattern, .constantScalar: number = 0
      case .reflect: number = 1
      case .symmetric: number = 2
      }
      return foreignValue(number, as: BNNSPaddingMode.self)
    }

    public var paddingBitPattern: UInt32 {
      switch self {
      case .constantBitPattern(let pattern): return pattern
      case .constantScalar(let scalar): return scalar.bitPattern
      case .reflect, .symmetric: return 0
      }
    }

    func fill(_ type: BNNSDataType) -> Double {
      switch self {
      case .constantScalar(let scalar): return Double(scalar)
      case .constantBitPattern(let pattern):
        var stored = pattern
        return withUnsafeBytes(of: &stored) { loadValue($0.baseAddress!, at: 0, type: type) }
      case .reflect, .symmetric: return 0
      }
    }

    // The input position that an outside position takes its value from.
    func source(_ position: Int, length: Int) -> Int? {
      if position >= 0 && position < length { return position }
      let mirrorsEdge: Bool
      switch self {
      case .constantBitPattern, .constantScalar: return nil
      case .reflect: mirrorsEdge = false
      case .symmetric: mirrorsEdge = true
      }
      if length == 1 { return 0 }
      let period = mirrorsEdge ? 2 * length : 2 * length - 2
      let folded = (position % period + period) % period
      if folded < length { return folded }
      return period - folded - (mirrorsEdge ? 1 : 0)
    }
  }

  public class PaddingLayer: BNNS.UnaryLayer {
    private let picks: WeightedPicks
    private let fill: Double
    private let count: Int

    public convenience init?(
      input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, mode: BNNS.PaddingMode,
      size: [(x: Int, y: Int)], filterParameters: BNNSFilterParameters? = nil
    ) {
      let from = input.dimensions
      guard size.count <= from.count else { return nil }
      let edges = size + [(x: Int, y: Int)](repeating: (0, 0), count: from.count - size.count)
      let to = zip(from, edges).map { $0 + $1.x + $1.y }
      guard product(to) == output.sampleCount else { return nil }
      let picks: WeightedPicks = (0 ..< product(to)).map { index in
        var place: [Int] = []
        for (axis, position) in coordinates(of: index, in: to).enumerated() {
          guard let source = mode.source(position - edges[axis].x, length: from[axis]) else { return [] }
          place.append(source)
        }
        return [(offset(of: place, in: from), 1)]
      }
      self.init(picks: picks, fill: mode.fill(input.data_type), count: input.sampleCount)
    }

    init(picks: WeightedPicks, fill: Double, count: Int) {
      self.picks = picks
      self.fill = fill
      self.count = count
      super.init()
    }

    override func compute(_ sample: [Double]) -> [Double] {
      return mixed(sample, picks, otherwise: fill)
    }

    override func slopes(_ sample: [Double], _ outputGradient: [Double]) -> [Double] {
      return mixedBack(outputGradient, picks, count: count)
    }
  }

  public class DropoutLayer: BNNS.UnaryLayer {
    private let rate: Double
    private let shared: UInt8
    private let dimensions: [Int]
    private var state: UInt64
    // The masks of the last pass forward, in sample order, for the pass backward.
    private var masks: [[Double]] = []

    public convenience init?(
      input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, rate: Float, seed: UInt32, control: UInt8,
      filterParameters: BNNSFilterParameters? = nil
    ) {
      guard rate >= 0, rate < 1, input.sampleCount == output.sampleCount else { return nil }
      self.init(
        rate: Double(rate), seed: seed == 0 ? UInt64.random(in: 1 ... .max) : UInt64(seed), shared: control,
        dimensions: input.dimensions)
    }

    init(rate: Double, seed: UInt64, shared: UInt8, dimensions: [Int]) {
      self.rate = rate
      self.state = seed
      self.shared = shared
      self.dimensions = dimensions
      super.init()
    }

    public override func apply(
      batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor
    ) throws {
      masks = []
      try super.apply(batchSize: batchSize, input: input, output: output)
    }

    // A set bit in the control value makes that dimension share one draw.
    private func drawMask() -> [Double] {
      var drawn = dimensions
      for axis in drawn.indices where shared >> axis & 1 == 1 { drawn[axis] = 1 }
      let kept = (0 ..< product(drawn)).map { _ -> Double in
        return randomFraction(&state) < rate ? 0 : 1 / (1 - rate)
      }
      return broadcastMap(from: drawn, to: dimensions).map { kept[$0] }
    }

    override func compute(_ sample: [Double]) -> [Double] {
      let mask = drawMask()
      masks.append(mask)
      return zip(sample, mask).map { $0 * $1 }
    }

    override func slopes(_ sample: [Double], _ outputGradient: [Double]) -> [Double] {
      guard !masks.isEmpty else { return outputGradient }
      let mask = masks.removeFirst()
      masks.append(mask)
      return zip(outputGradient, mask).map { $0 * $1 }
    }
  }

  public enum InterpolationMethod {
    case linear
    case nearestNeighbor
  }

  public class ResizeLayer: BNNS.UnaryLayer {
    private let picks: WeightedPicks
    private let count: Int

    public convenience init?(
      interpolationMethod: BNNS.InterpolationMethod, input: BNNSNDArrayDescriptor,
      output: BNNSNDArrayDescriptor, alignsCorners: Bool, filterParameters: BNNSFilterParameters? = nil
    ) {
      let from = imageSize(input)
      let to = imageSize(output)
      guard from.channels == to.channels, input.sampleCount > 0, output.sampleCount > 0 else { return nil }
      let nearest = interpolationMethod == .nearestNeighbor
      func axis(_ old: Int, _ new: Int) -> [[(place: Int, share: Double)]] {
        return (0 ..< new).map { index in
          let scale = Double(old) / Double(new)
          var position = (Double(index) + 0.5) * scale - 0.5
          if alignsCorners {
            position = new > 1 ? Double(index * (old - 1)) / Double(new - 1) : 0
          } else if nearest {
            position = (Double(index) * scale).rounded(.down)
          }
          return neighbours(position, length: old, nearest: nearest, holdInside: true)
        }
      }
      let picks = planePicks(from: from, across: axis(from.width, to.width), down: axis(from.height, to.height))
      self.init(picks: picks, count: input.sampleCount)
    }

    init(picks: WeightedPicks, count: Int) {
      self.picks = picks
      self.count = count
      super.init()
    }

    override func compute(_ sample: [Double]) -> [Double] {
      return mixed(sample, picks)
    }

    override func slopes(_ sample: [Double], _ outputGradient: [Double]) -> [Double] {
      return mixedBack(outputGradient, picks, count: count)
    }
  }

  public class CropResizeLayer {
    public enum BoxCoordinateMode {
      case cornersHeightFirst
      case cornersWidthFirst
      case centerSizeHeightFirst
      case centerSizeWidthFirst
    }

    public enum LinearSamplingMode {
      case `default`
      case alignCorners
      case unalignCorners
      case strictAlignCorners
      case offsetCorners
    }

    private let normalized: Bool
    private let spatialScale: Double
    private let outside: Double
    private let sampling: LinearSamplingMode
    private let boxMode: BoxCoordinateMode

    public init(
      coordinatesAreNormalized: Bool, spatialScale: Float, extrapolationValue: Float = 0,
      samplingMode: BNNS.CropResizeLayer.LinearSamplingMode = .default,
      boxCoordinateMode: BNNS.CropResizeLayer.BoxCoordinateMode
    ) {
      normalized = coordinatesAreNormalized
      self.spatialScale = Double(spatialScale)
      outside = Double(extrapolationValue)
      sampling = samplingMode
      boxMode = boxCoordinateMode
    }

    // The box as left, top, right, bottom in pixels of the input.
    private func corners(_ box: [Double], width: Int, height: Int) -> (Double, Double, Double, Double) {
      var result: (Double, Double, Double, Double)
      switch boxMode {
      case .cornersHeightFirst: result = (box[1], box[0], box[3], box[2])
      case .cornersWidthFirst: result = (box[0], box[1], box[2], box[3])
      case .centerSizeHeightFirst:
        result = (box[1] - box[3] / 2, box[0] - box[2] / 2, box[1] + box[3] / 2, box[0] + box[2] / 2)
      case .centerSizeWidthFirst:
        result = (box[0] - box[2] / 2, box[1] - box[3] / 2, box[0] + box[2] / 2, box[1] + box[3] / 2)
      }
      let across = normalized ? Double(width - 1) : spatialScale
      let down = normalized ? Double(height - 1) : spatialScale
      return (result.0 * across, result.1 * down, result.2 * across, result.3 * down)
    }

    private func axis(_ low: Double, _ high: Double, count: Int, length: Int) -> [[(place: Int, share: Double)]] {
      return (0 ..< count).map { index in
        let position: Double
        switch sampling {
        case .default, .alignCorners, .strictAlignCorners:
          position = count > 1 ? low + Double(index) * (high - low) / Double(count - 1) : (low + high) / 2
        case .unalignCorners: position = low + Double(index) * (high - low) / Double(count)
        case .offsetCorners: position = low + (Double(index) + 0.5) * (high - low) / Double(count) - 0.5
        }
        return neighbours(position, length: length, nearest: false, holdInside: false)
      }
    }

    private func picks(
      input: BNNSNDArrayDescriptor, regionOfInterest: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor
    ) -> WeightedPicks {
      let from = imageSize(input)
      let to = imageSize(output)
      let boxes = regionOfInterest.values()
      var picks: WeightedPicks = []
      for start in stride(from: 0, to: boxes.count - 3, by: 4) where picks.count < output.sampleCount {
        let box = corners(Array(boxes[start ..< start + 4]), width: from.width, height: from.height)
        picks += planePicks(
          from: from, across: axis(box.0, box.2, count: to.width, length: from.width),
          down: axis(box.1, box.3, count: to.height, length: from.height))
      }
      return picks
    }

    public func apply(
      input: BNNSNDArrayDescriptor, regionOfInterest: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      filterParameters: BNNSFilterParameters? = nil
    ) throws {
      guard input.data != nil, regionOfInterest.data != nil, output.data != nil else {
        throw BNNS.Error.arrayDescriptorInvalidData
      }
      let picks = picks(input: input, regionOfInterest: regionOfInterest, output: output)
      output.setValues(mixed(input.values(), picks, otherwise: outside))
    }

    public func applyBackward(
      regionOfInterest: BNNSNDArrayDescriptor, outputGradient: BNNSNDArrayDescriptor,
      generatingInputGradient inputGradient: BNNSNDArrayDescriptor, filterParameters: BNNSFilterParameters? = nil
    ) throws {
      guard regionOfInterest.data != nil, outputGradient.data != nil, inputGradient.data != nil else {
        throw BNNS.Error.arrayDescriptorInvalidData
      }
      let picks = picks(input: inputGradient, regionOfInterest: regionOfInterest, output: outputGradient)
      inputGradient.setValues(mixedBack(outputGradient.values(), picks, count: inputGradient.sampleCount))
    }
  }
}
