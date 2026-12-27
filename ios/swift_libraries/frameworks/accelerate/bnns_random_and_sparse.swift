// Random numbers, whole number quantizing, sparse weights and nearest neighbour search.
//
// Used by games that prepare or search neural network data.
// Uses the matrix view and array descriptors.
//
// Main parts, in order: the random source, the generator, random arrays, quantizing, sparse, neighbours.

import Foundation

// A fraction from zero up to one, moving the state on.
func randomFraction(_ state: inout UInt64) -> Double {
  state = state &+ 0x9E37_79B9_7F4A_7C15
  var mixed = state
  mixed = (mixed ^ (mixed >> 30)) &* 0xBF58_476D_1CE4_E5B9
  mixed = (mixed ^ (mixed >> 27)) &* 0x94D0_49BB_1331_11EB
  mixed ^= mixed >> 31
  return Double(mixed >> 11) / 9007199254740992
}

extension BNNS {
  public enum RandomGeneratorMethod {
    case aesCtr
  }

  public class RandomGeneratorState {
    var position: UInt64

    init(_ position: UInt64) { self.position = position }
  }

  public class RandomGenerator {
    var position: UInt64

    public init?(
      method: BNNS.RandomGeneratorMethod, seed: UInt64? = nil, filterParameters: BNNSFilterParameters? = nil
    ) {
      position = seed ?? UInt64.random(in: 0 ... .max)
    }

    public var state: BNNS.RandomGeneratorState {
      get { return RandomGeneratorState(position) }
      set { position = newValue.position }
    }

    func next() -> Double {
      return randomFraction(&position)
    }
  }

  private static func scaling(
    _ values: [Double], input: BNNSNDArrayDescriptor, axis: Int?, scale: BNNSNDArrayDescriptor?,
    bias: BNNSNDArrayDescriptor?, _ change: (Double, Double, Double) -> Double
  ) -> [Double] {
    let scales = scale?.values() ?? []
    let biases = bias?.values() ?? []
    let dimensions = input.dimensions
    let step = axis.map { packedSteps(dimensions)[$0] } ?? 0
    return values.enumerated().map { index, value in
      let slice = axis.map { index % input.sampleCount / step % dimensions[$0] } ?? 0
      return change(
        value, scales.isEmpty ? 1 : scales[slice % scales.count],
        biases.isEmpty ? 0 : biases[slice % biases.count])
    }
  }

  public static func quantize(
    batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, axis: Int? = nil,
    scale: BNNSNDArrayDescriptor?, bias: BNNSNDArrayDescriptor?, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    guard input.data != nil, output.data != nil else { throw BNNS.Error.arrayDescriptorInvalidData }
    let result = scaling(
      input.values(samples: batchSize), input: input, axis: axis, scale: scale, bias: bias
    ) { value, factor, shift in value / factor + shift }
    output.setValues(result, samples: batchSize)
  }

  public static func dequantize(
    batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, axis: Int? = nil,
    scale: BNNSNDArrayDescriptor?, bias: BNNSNDArrayDescriptor?, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    guard input.data != nil, output.data != nil else { throw BNNS.Error.arrayDescriptorInvalidData }
    let result = scaling(
      input.values(samples: batchSize), input: input, axis: axis, scale: scale, bias: bias
    ) { value, factor, shift in (value - shift) * factor }
    output.setValues(result, samples: batchSize)
  }

  public enum SparsityType {
    case unstructured
  }

  public struct SparseParameters {
    public let type: BNNS.SparsityType
    public let ratio: (numerator: UInt32, denominator: UInt32)
    public let targetSystem: BNNSTargetSystem

    public init(
      type: BNNS.SparsityType = .unstructured, ratio: (numerator: UInt32, denominator: UInt32),
      targetSystem: BNNSTargetSystem
    ) {
      self.type = type
      self.ratio = ratio
      self.targetSystem = targetSystem
    }
  }

  public enum SparseLayout {
    case coo(indices: BNNSNDArrayDescriptor)
    case csr(columnIndices: BNNSNDArrayDescriptor, rowStarts: BNNSNDArrayDescriptor)
  }

  public struct NearestNeighbors {
    private final class Store {
      var samples: [[Double]] = []
    }

    private let store = Store()
    private let capacity: Int
    private let dimensionCount: Int
    private let neighborCount: Int

    public init(capacity: Int, dimensionCount: Int, neighborCount: Int, dataType: BNNSDataType) {
      self.capacity = capacity
      self.dimensionCount = dimensionCount
      self.neighborCount = neighborCount
    }

    public func append(samples: BNNSNDArrayDescriptor) {
      let values = samples.values()
      let width = max(dimensionCount, 1)
      for start in stride(from: 0, to: values.count - width + 1, by: width) where store.samples.count < capacity {
        store.samples.append(Array(values[start ..< start + width]))
      }
    }

    // The closest others of one sample, or of every sample, by squared distance.
    public func apply(index: Int?, outputIndices: BNNSNDArrayDescriptor, outputDistances: BNNSNDArrayDescriptor) {
      var indices: [Double] = []
      var distances: [Double] = []
      let asked = index.map { [$0] } ?? Array(store.samples.indices)
      for one in asked where store.samples.indices.contains(one) {
        let from = store.samples[one]
        var others: [(place: Int, distance: Double)] = []
        for (place, sample) in store.samples.enumerated() where place != one {
          others.append((place, zip(from, sample).reduce(0) { $0 + ($1.0 - $1.1) * ($1.0 - $1.1) }))
        }
        others.sort { $0.distance < $1.distance }
        for rank in 0 ..< neighborCount {
          indices.append(rank < others.count ? Double(others[rank].place) : -1)
          distances.append(rank < others.count ? others[rank].distance : .infinity)
        }
      }
      outputIndices.setValues(indices)
      outputDistances.setValues(distances)
    }
  }
}

extension BNNS.FullyConnectedLayer {
  // The layers here multiply full matrices, so sparse weights are spread out into one.
  public static func sparsify(
    batchSize: Int = 1, inputLayout layout: BNNS.SparseLayout, inputDenseShape: BNNSNDArrayDescriptor,
    inputValues: BNNSNDArrayDescriptor, output: inout BNNSNDArrayDescriptor,
    sparseParameters: BNNS.SparseParameters? = nil, workspace: UnsafeMutableRawBufferPointer? = nil,
    filterParameters: BNNSFilterParameters? = nil
  ) throws {
    let matrix = MatrixStack(inputDenseShape, transposed: false)
    let values = inputValues.values()
    var dense = [Double](repeating: 0, count: inputDenseShape.sampleCount)
    var places: [(row: Int, column: Int)] = []
    switch layout {
    case .coo(let indices):
      let numbers = indices.values().map { Int($0) }
      places = (0 ..< numbers.count / 2).map { (numbers[2 * $0], numbers[2 * $0 + 1]) }
    case .csr(let columnIndices, let rowStarts):
      let columns = columnIndices.values().map { Int($0) }
      let starts = rowStarts.values().map { Int($0) }
      for row in 0 ..< matrix.rows where row < starts.count {
        let end = row + 1 < starts.count ? starts[row + 1] : columns.count
        for index in starts[row] ..< max(end, starts[row]) where index < columns.count {
          places.append((row, columns[index]))
        }
      }
    }
    for (value, place) in zip(values, places) {
      guard place.row >= 0, place.row < matrix.rows, place.column >= 0, place.column < matrix.columns else {
        throw BNNS.Error.layerApplyFail
      }
      dense[matrix.place(0, place.row, place.column)] = value
    }
    if output.data == nil || output.sampleCount != dense.count {
      var full = inputDenseShape
      full.data_type = inputValues.data_type
      full.data = UnsafeMutableRawPointer.allocate(
        byteCount: max(dense.count * byteCount(of: inputValues.data_type), 1), alignment: 16)
      output = full
    }
    output.setValues(dense)
  }
}

extension BNNSNDArrayDescriptor {
  private static func allocate<Scalar: BNNSScalar>(
    _ values: (Int) -> [Scalar], shape: BNNS.Shape, batchSize: Int
  ) -> BNNSNDArrayDescriptor? {
    let count = shape.batchStride * max(batchSize, 1)
    return allocate(initializingFrom: values(count), shape: shape, batchSize: batchSize)
  }

  public static func allocate<Scalar: BNNSScalar & BinaryFloatingPoint>(
    randomUniformUsing generator: BNNS.RandomGenerator, range: ClosedRange<Scalar>, shape: BNNS.Shape,
    batchSize: Int = 1
  ) -> BNNSNDArrayDescriptor? {
    let low = Double(range.lowerBound)
    let span = Double(range.upperBound) - low
    let values = { (count: Int) in (0 ..< count).map { _ in Scalar(low + span * generator.next()) } }
    return allocate(values, shape: shape, batchSize: batchSize)
  }

  public static func allocate<Scalar: BNNSScalar & FixedWidthInteger>(
    randomUniformUsing generator: BNNS.RandomGenerator, range: ClosedRange<Scalar>, shape: BNNS.Shape,
    batchSize: Int = 1
  ) -> BNNSNDArrayDescriptor? {
    let low = Double(range.lowerBound)
    let span = Double(range.upperBound) - low + 1
    let values = { (count: Int) in
      (0 ..< count).map { _ in Scalar(low + (span * generator.next()).rounded(.down)) }
    }
    return allocate(values, shape: shape, batchSize: batchSize)
  }

  public static func allocate<Scalar: BNNSScalar & BinaryFloatingPoint>(
    randomNormalUsing generator: BNNS.RandomGenerator, mean: Scalar, standardDeviation: Scalar, shape: BNNS.Shape,
    batchSize: Int = 1
  ) -> BNNSNDArrayDescriptor? {
    let values = { (count: Int) in
      (0 ..< count).map { _ -> Scalar in
        let radius = (-2 * Swift._log(1 - generator.next())).squareRoot()
        let normal = radius * Swift._cos(2 * Double.pi * generator.next())
        return mean + standardDeviation * Scalar(normal)
      }
    }
    return allocate(values, shape: shape, batchSize: batchSize)
  }
}
