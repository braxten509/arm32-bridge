// Single calls that move, pick, compare and limit array values.
//
// Used by games that prepare data around their neural networks.
// Uses the index math and array descriptors.
//
// Main parts, in order: copying, transposing, tiling, bands, shuffling, gathering, scattering, best values,
// comparing, clipping and norms.

extension BNNS {
  private static func checkData(_ descriptors: BNNSNDArrayDescriptor...) throws {
    if descriptors.contains(where: { $0.data == nil }) { throw BNNS.Error.arrayDescriptorInvalidData }
  }

  public static func copy(
    _ source: BNNSNDArrayDescriptor, to destination: BNNSNDArrayDescriptor,
    filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(source, destination)
    destination.setValues(source.values())
  }

  public static func transpose(
    input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, firstTransposeAxis: Int, secondTransposeAxis: Int,
    filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(input, output)
    var order = Array(input.dimensions.indices)
    guard order.indices.contains(firstTransposeAxis), order.indices.contains(secondTransposeAxis) else {
      throw BNNS.Error.layerApplyFail
    }
    order.swapAt(firstTransposeAxis, secondTransposeAxis)
    guard let layer = PermuteLayer(input: input, output: output, permutation: order) else {
      throw BNNS.Error.unableToCreateLayer
    }
    try layer.apply(batchSize: 1, input: input, output: output)
  }

  public static func tile(
    input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(input, output)
    let from = input.dimensions
    let to = output.dimensions
    let values = input.values()
    let narrow = from + [Int](repeating: 1, count: max(to.count - from.count, 0))
    let result = (0 ..< output.sampleCount).map { index -> Double in
      let place = zip(coordinates(of: index, in: to), narrow).map { $0 % $1 }
      return values[offset(of: place, in: narrow)]
    }
    output.setValues(result)
  }

  public static func tileBackward(
    outputGradient: BNNSNDArrayDescriptor, generatingInputGradient inputGradient: BNNSNDArrayDescriptor,
    filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(outputGradient, inputGradient)
    let wide = outputGradient.dimensions
    let missing = max(wide.count - inputGradient.dimensions.count, 0)
    let narrow = inputGradient.dimensions + [Int](repeating: 1, count: missing)
    var result = [Double](repeating: 0, count: inputGradient.sampleCount)
    for (index, change) in outputGradient.values().enumerated() {
      let place = zip(coordinates(of: index, in: wide), narrow).map { $0 % $1 }
      result[offset(of: place, in: narrow)] += change
    }
    inputGradient.setValues(result)
  }

  // Dimension zero counts columns and dimension one rows.
  public static func copyBandPart(
    _ source: BNNSNDArrayDescriptor, to destination: BNNSNDArrayDescriptor, lowerBandCount: Int?,
    upperBandCount: Int?, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(source, destination)
    let size = source.dimensions + [1]
    let result = source.values().enumerated().map { index, value -> Double in
      let column = index % size[0]
      let row = index / size[0] % size[1]
      if let lower = lowerBandCount, row - column > lower { return 0 }
      if let upper = upperBandCount, column - row > upper { return 0 }
      return value
    }
    destination.setValues(result)
  }

  public enum ShuffleType {
    case depthToSpaceNCHW
    case spaceToDepthNCHW
  }

  public static func shuffle(
    _ shuffleType: BNNS.ShuffleType, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(input, output)
    let toSpace = shuffleType == .depthToSpaceNCHW
    let wide = imageSize(toSpace ? output : input)
    let deep = imageSize(toSpace ? input : output)
    let factor = max(wide.width / max(deep.width, 1), 1)
    let values = input.values()
    var result = [Double](repeating: 0, count: output.sampleCount)
    for channel in 0 ..< wide.channels {
      for y in 0 ..< wide.height {
        for x in 0 ..< wide.width {
          let spread = x + wide.width * (y + wide.height * channel)
          let deepChannel = channel * factor * factor + y % factor * factor + x % factor
          let packed = x / factor + deep.width * (y / factor + deep.height * deepChannel)
          if toSpace { result[spread] = values[packed] } else { result[packed] = values[spread] }
        }
      }
    }
    output.setValues(result)
  }

  // Coordinates with one axis replaced, for gathering and scattering along it.
  private static func along(
    _ axis: Int, of dimensions: [Int], index: Int, picks: [Double], count: [Int]
  ) -> (pick: Int, place: Int) {
    var place = coordinates(of: index, in: count)
    let pick = place[axis]
    place[axis] = Int(picks[pick])
    return (pick, offset(of: place, in: dimensions))
  }

  public static func gather(
    input: BNNSNDArrayDescriptor, indices: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, axis: Int,
    filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(input, indices, output)
    let values = input.values()
    let picks = indices.values()
    let shape = output.dimensions
    let result = (0 ..< output.sampleCount).map { index -> Double in
      values[along(axis, of: input.dimensions, index: index, picks: picks, count: shape).place]
    }
    output.setValues(result)
  }

  // Each index tuple addresses the slowest dimensions, outermost first.
  private static func tupleStarts(_ indices: BNNSNDArrayDescriptor, into dimensions: [Int]) -> [Int] {
    let width = max(indices.dimensions.first ?? 1, 1)
    let numbers = indices.values().map { Int($0) }
    let steps = packedSteps(dimensions)
    return (0 ..< numbers.count / width).map { tuple in
      (0 ..< width).reduce(0) { $0 + numbers[tuple * width + $1] * steps[dimensions.count - 1 - $1] }
    }
  }

  public static func gatherND(
    input: BNNSNDArrayDescriptor, indices: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(input, indices, output)
    let values = input.values()
    let starts = tupleStarts(indices, into: input.dimensions)
    let slice = output.sampleCount / max(starts.count, 1)
    output.setValues(starts.flatMap { start in (0 ..< slice).map { values[start + $0] } })
  }

  // Values that land on the same place are reduced together.
  private static func scatterValues(
    _ values: [Double], to places: [Int], into output: BNNSNDArrayDescriptor,
    reductionFunction: BNNS.ReductionFunction?
  ) {
    var result = output.values()
    var landed: [Int: [Double]] = [:]
    for (value, place) in zip(values, places) where result.indices.contains(place) {
      landed[place, default: []].append(value)
    }
    for (place, group) in landed {
      result[place] = reductionFunction?.value(group) ?? group[group.count - 1]
    }
    output.setValues(result)
  }

  public static func scatter(
    input: BNNSNDArrayDescriptor, indices: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, axis: Int,
    reductionFunction: BNNS.ReductionFunction, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(input, indices, output)
    let picks = indices.values()
    let places = (0 ..< input.sampleCount).map {
      along(axis, of: output.dimensions, index: $0, picks: picks, count: input.dimensions).place
    }
    scatterValues(input.values(), to: places, into: output, reductionFunction: reductionFunction)
  }

  public static func scatter(
    input: BNNSNDArrayDescriptor, indices: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, axis: Int,
    filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(input, indices, output)
    let picks = indices.values()
    let places = (0 ..< input.sampleCount).map {
      along(axis, of: output.dimensions, index: $0, picks: picks, count: input.dimensions).place
    }
    scatterValues(input.values(), to: places, into: output, reductionFunction: nil)
  }

  private static func tuplePlaces(
    _ input: BNNSNDArrayDescriptor, _ indices: BNNSNDArrayDescriptor, _ output: BNNSNDArrayDescriptor
  ) -> [Int] {
    let starts = tupleStarts(indices, into: output.dimensions)
    let slice = input.sampleCount / max(starts.count, 1)
    return starts.flatMap { start in (0 ..< slice).map { start + $0 } }
  }

  public static func scatterND(
    input: BNNSNDArrayDescriptor, indices: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    reductionFunction: BNNS.ReductionFunction, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(input, indices, output)
    scatterValues(
      input.values(), to: tuplePlaces(input, indices, output), into: output, reductionFunction: reductionFunction)
  }

  public static func scatterND(
    input: BNNSNDArrayDescriptor, indices: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(input, indices, output)
    scatterValues(input.values(), to: tuplePlaces(input, indices, output), into: output, reductionFunction: nil)
  }

  public static func applyTopK(
    k: Int, input: BNNSNDArrayDescriptor, bestValues: BNNSNDArrayDescriptor, bestIndices: BNNSNDArrayDescriptor,
    axis: Int, batchSize: Int, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(input, bestValues, bestIndices)
    let shape = input.dimensions
    let parts = groups(of: shape, along: [axis])
    var narrow = shape
    narrow[axis] = k
    var allValues: [Double] = []
    var allIndices: [Double] = []
    let values = input.values(samples: batchSize)
    for sample in 0 ..< batchSize {
      var best = [Double](repeating: 0, count: product(narrow))
      var where_ = best
      for (number, part) in parts.enumerated() {
        let line = part.map { values[sample * input.sampleCount + $0] }
        let order = line.indices.sorted { line[$0] > line[$1] }.prefix(k)
        var place = coordinates(of: number, in: shape.enumerated().map { $0.offset == axis ? 1 : $0.element })
        for (rank, index) in order.enumerated() {
          place[axis] = rank
          best[offset(of: place, in: narrow)] = line[index]
          where_[offset(of: place, in: narrow)] = Double(index)
        }
      }
      allValues += best
      allIndices += where_
    }
    bestValues.setValues(allValues, samples: batchSize)
    bestIndices.setValues(allIndices, samples: batchSize)
  }

  public static func applyInTopK(
    k: Int, input: BNNSNDArrayDescriptor, testIndices: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    axis: Int, batchSize: Int, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try checkData(input, testIndices, output)
    let parts = groups(of: input.dimensions, along: [axis])
    let values = input.values(samples: batchSize)
    let tests = testIndices.values(samples: batchSize)
    var result: [Double] = []
    for sample in 0 ..< batchSize {
      for (number, part) in parts.enumerated() {
        let line = part.map { values[sample * input.sampleCount + $0] }
        let test = Int(tests[sample * parts.count + number])
        let higher = line.indices.contains(test) ? line.filter { $0 > line[test] }.count : k
        result.append(higher < k ? 1 : 0)
      }
    }
    output.setValues(result, samples: batchSize)
  }

  @frozen public struct RelationalOperator {
    @usableFromInline internal var value: BNNSRelationalOperator
    @usableFromInline @inline(__always) internal init(_ value: BNNSRelationalOperator) { self.value = value }

    func test(_ x: Double, _ y: Double) -> Bool {
      let number = withUnsafeBytes(of: value) { $0.load(as: UInt32.self) }
      func same(_ other: BNNSRelationalOperator) -> Bool {
        return withUnsafeBytes(of: other) { $0.load(as: UInt32.self) } == number
      }
      if same(BNNSRelationalOperatorEqual) { return x == y }
      if same(BNNSRelationalOperatorLess) { return x < y }
      if same(BNNSRelationalOperatorLessEqual) { return x <= y }
      if same(BNNSRelationalOperatorGreater) { return x > y }
      if same(BNNSRelationalOperatorGreaterEqual) { return x >= y }
      if same(BNNSRelationalOperatorNotEqual) { return x != y }
      let first = x != 0
      let second = y != 0
      if same(BNNSRelationalOperatorLogicalAND) { return first && second }
      if same(BNNSRelationalOperatorLogicalOR) { return first || second }
      if same(BNNSRelationalOperatorLogicalNOT) { return !first }
      if same(BNNSRelationalOperatorLogicalNAND) { return !(first && second) }
      if same(BNNSRelationalOperatorLogicalNOR) { return !(first || second) }
      return first != second
    }
  }

  public static func compare(
    _ inputA: BNNSNDArrayDescriptor, _ inputB: BNNSNDArrayDescriptor,
    using relationalOperator: BNNS.RelationalOperator, output: BNNSNDArrayDescriptor
  ) throws {
    try checkData(inputA, inputB, output)
    let first = inputA.values()
    let second = inputB.values()
    let firstMap = broadcastMap(from: inputA.dimensions, to: output.dimensions)
    let secondMap = broadcastMap(from: inputB.dimensions, to: output.dimensions)
    let result = (0 ..< output.sampleCount).map { index -> Double in
      relationalOperator.test(first[firstMap[index]], second[secondMap[index]]) ? 1 : 0
    }
    output.setValues(result)
  }

  public static func clip(
    to bounds: ClosedRange<Float>, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor
  ) throws {
    try checkData(input, output)
    output.setValues(input.values().map { min(max($0, Double(bounds.lowerBound)), Double(bounds.upperBound)) })
  }

  public static func clipByNorm(
    threshold: Float, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, axes: [Int]? = nil
  ) throws {
    try checkData(input, output)
    let values = input.values()
    var result = values
    let limit = Double(threshold)
    for part in groups(of: input.dimensions, along: axes ?? Array(input.dimensions.indices)) {
      let length = part.reduce(0) { $0 + values[$1] * values[$1] }.squareRoot()
      if length > limit { for place in part { result[place] = values[place] * limit / length } }
    }
    output.setValues(result)
  }

  public static func clipByGlobalNorm(
    threshold: Float, inputs: [BNNSNDArrayDescriptor], outputs: [BNNSNDArrayDescriptor], globalNorm: Float = 0
  ) throws {
    guard inputs.count == outputs.count else { throw BNNS.Error.layerApplyFail }
    let values = inputs.map { $0.values() }
    var length = Double(globalNorm)
    if length == 0 { length = values.joined().reduce(0) { $0 + $1 * $1 }.squareRoot() }
    let factor = length > Double(threshold) ? Double(threshold) / length : 1
    for (part, output) in zip(values, outputs) { output.setValues(part.map { $0 * factor }) }
  }

  public static func computeNorm(
    input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, axes: [Int]? = nil
  ) throws {
    try checkData(input, output)
    let values = input.values()
    let parts = groups(of: input.dimensions, along: axes ?? Array(input.dimensions.indices))
    output.setValues(parts.map { part in part.reduce(0) { $0 + values[$1] * values[$1] }.squareRoot() })
  }

  public static func computeNormBackward(
    input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, axes: [Int]? = nil,
    outputGradient: BNNSNDArrayDescriptor, generatingInputGradient inputGradient: BNNSNDArrayDescriptor
  ) throws {
    try checkData(input, outputGradient, inputGradient)
    let values = input.values()
    let changes = outputGradient.values()
    var result = values.map { _ in 0.0 }
    let parts = groups(of: input.dimensions, along: axes ?? Array(input.dimensions.indices))
    for (number, part) in parts.enumerated() {
      let length = part.reduce(0) { $0 + values[$1] * values[$1] }.squareRoot()
      if length > 0 { for place in part { result[place] = changes[number] * values[place] / length } }
    }
    inputGradient.setValues(result)
  }

  @frozen public struct Norm: Equatable {
    public var rawValue: Float
    @_alwaysEmitIntoClient public init(rawValue: Float) { self.rawValue = rawValue }
    @_alwaysEmitIntoClient public static var l1: BNNS.Norm { return Norm(rawValue: 1) }
    @_alwaysEmitIntoClient public static var taxicab: BNNS.Norm { return Norm(rawValue: 1) }
    @_alwaysEmitIntoClient public static var l2: BNNS.Norm { return Norm(rawValue: 2) }
    @_alwaysEmitIntoClient public static var euclidean: BNNS.Norm { return Norm(rawValue: 2) }
    @_alwaysEmitIntoClient public static var lInfinity: BNNS.Norm { return Norm(rawValue: .infinity) }
    @_alwaysEmitIntoClient public static var maximum: BNNS.Norm { return Norm(rawValue: .infinity) }
  }
}
