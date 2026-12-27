// Reducing dimensions to one value each: sums, extremes, averages and lengths.
//
// Used by games that run neural networks, and by compiled graphs built in Swift.
// Uses the index math, the layer base class and array descriptors.
//
// Main parts, in order: the functions, their values and slopes, the one call, the layer.

import Foundation

extension BNNS {
  public enum ReductionFunction {
    case max
    case min
    case maxIndex
    case argMax
    case minIndex
    case argMin
    case mean
    case meanNonZero
    case sum
    case sumOfSquares
    case sumOfLogs(epsilon: Float)
    case sumOfAbsolutes
    case logicalOr
    case any
    case logicalAnd
    case all
    case l2Norm
    case logSumExp
    case product

    public var bnnsReduceFunction: BNNSReduceFunction {
      let number: Int
      switch self {
      case .max: number = 0
      case .min: number = 1
      case .maxIndex, .argMax: number = 2
      case .minIndex, .argMin: number = 3
      case .mean: number = 4
      case .meanNonZero: number = 5
      case .sum: number = 6
      case .sumOfAbsolutes: number = 7
      case .sumOfSquares: number = 8
      case .sumOfLogs: number = 9
      case .logicalOr, .any: number = 10
      case .logicalAnd, .all: number = 11
      case .l2Norm: number = 12
      case .logSumExp: number = 13
      case .product: number = 14
      }
      return foreignValue(number, as: BNNSReduceFunction.self)
    }

    func value(_ values: [Double]) -> Double {
      let count = Double(Swift.max(values.count, 1))
      switch self {
      case .max: return values.max() ?? 0
      case .min: return values.min() ?? 0
      case .maxIndex, .argMax: return Double(values.indices.max { values[$0] < values[$1] } ?? 0)
      case .minIndex, .argMin: return Double(values.indices.min { values[$0] < values[$1] } ?? 0)
      case .mean: return values.reduce(0, +) / count
      case .meanNonZero:
        let used = values.filter { $0 != 0 }
        return used.isEmpty ? 0 : used.reduce(0, +) / Double(used.count)
      case .sum: return values.reduce(0, +)
      case .sumOfSquares: return values.reduce(0) { $0 + $1 * $1 }
      case .sumOfLogs(let epsilon): return values.reduce(0) { $0 + Swift._log($1 + Double(epsilon)) }
      case .sumOfAbsolutes: return values.reduce(0) { $0 + Swift.abs($1) }
      case .logicalOr, .any: return values.contains { $0 != 0 } ? 1 : 0
      case .logicalAnd, .all: return values.allSatisfy { $0 != 0 } ? 1 : 0
      case .l2Norm: return values.reduce(0) { $0 + $1 * $1 }.squareRoot()
      case .logSumExp:
        let top = values.max() ?? 0
        return top + Swift._log(values.reduce(0) { $0 + Swift._exp($1 - top) })
      case .product: return values.reduce(1, *)
      }
    }

    // The change of each value for a given change of the reduced one.
    func slopes(_ values: [Double], _ change: Double) -> [Double] {
      var result = [Double](repeating: 0, count: values.count)
      switch self {
      case .max, .min:
        let best = value(values)
        if let place = values.firstIndex(of: best) { result[place] = change }
      case .mean: result = values.map { _ in change / Double(Swift.max(values.count, 1)) }
      case .meanNonZero:
        let used = values.filter { $0 != 0 }.count
        result = values.map { $0 == 0 ? 0 : change / Double(used) }
      case .sum: result = values.map { _ in change }
      case .sumOfSquares: result = values.map { 2 * $0 * change }
      case .sumOfLogs(let epsilon): result = values.map { change / ($0 + Double(epsilon)) }
      case .sumOfAbsolutes: result = values.map { $0 > 0 ? change : ($0 < 0 ? -change : 0) }
      case .l2Norm:
        let length = value(values)
        if length > 0 { result = values.map { change * $0 / length } }
      case .logSumExp: result = softmaxValues(values).map { $0 * change }
      case .product:
        for index in values.indices {
          var others = values
          others.remove(at: index)
          result[index] = others.reduce(change, *)
        }
      case .maxIndex, .argMax, .minIndex, .argMin, .logicalOr, .any, .logicalAnd, .all: break
      }
      return result
    }
  }

  // The positions of one input sample that each output value is made of.
  private static func reducedGroups(_ input: BNNSNDArrayDescriptor, _ output: BNNSNDArrayDescriptor) -> [[Int]] {
    let from = input.dimensions
    let to = output.dimensions + [Int](repeating: 1, count: Swift.max(from.count - output.dimensions.count, 0))
    let axes = from.indices.filter { to[$0] == 1 && from[$0] != 1 }
    return groups(of: from, along: axes)
  }

  private static func reduce(
    _ reductionFunction: BNNS.ReductionFunction, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    weights: BNNSNDArrayDescriptor?, batch: Int
  ) {
    let parts = reducedGroups(input, output)
    let factors = weights?.values() ?? []
    let result = eachSample(input.values(samples: batch), batchSize: batch) { sample in
      parts.map { part in
        reductionFunction.value(part.map { factors.isEmpty ? sample[$0] : sample[$0] * factors[$0 % factors.count] })
      }
    }
    output.setValues(result, samples: batch)
  }

  public static func applyReduction(
    _ reductionFunction: BNNS.ReductionFunction, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    weights: BNNSNDArrayDescriptor?, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    guard input.data != nil, output.data != nil else { throw BNNS.Error.arrayDescriptorInvalidData }
    reduce(reductionFunction, input: input, output: output, weights: weights, batch: 1)
  }

  public class ReductionLayer: BNNS.UnaryLayer {
    private let function: BNNS.ReductionFunction
    private let parts: [[Int]]
    private let weights: BNNSNDArrayDescriptor?

    public convenience init?(
      function reductionFunction: BNNS.ReductionFunction, input: BNNSNDArrayDescriptor,
      output: BNNSNDArrayDescriptor, weights: BNNSNDArrayDescriptor?,
      filterParameters: BNNSFilterParameters? = nil
    ) {
      let parts = BNNS.reducedGroups(input, output)
      guard parts.count == output.sampleCount else { return nil }
      self.init(reductionFunction, parts: parts, weights: weights)
    }

    init(_ function: BNNS.ReductionFunction, parts: [[Int]], weights: BNNSNDArrayDescriptor?) {
      self.function = function
      self.parts = parts
      self.weights = weights
      super.init()
    }

    override func compute(_ sample: [Double]) -> [Double] {
      let factors = weights?.values() ?? []
      return parts.map { part in
        function.value(part.map { factors.isEmpty ? sample[$0] : sample[$0] * factors[$0 % factors.count] })
      }
    }

    override func slopes(_ sample: [Double], _ outputGradient: [Double]) -> [Double] {
      let factors = weights?.values() ?? []
      var result = sample.map { _ in 0.0 }
      for (number, part) in parts.enumerated() {
        let used = part.map { factors.isEmpty ? sample[$0] : sample[$0] * factors[$0 % factors.count] }
        for (place, change) in zip(part, function.slopes(used, outputGradient[number])) {
          result[place] += factors.isEmpty ? change : change * factors[place % factors.count]
        }
      }
      return result
    }

    public func applyBackward(
      batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      outputGradient: BNNSNDArrayDescriptor, generatingInputGradient inputGradient: BNNSNDArrayDescriptor,
      generatingWeightsGradient weightsGradient: BNNSNDArrayDescriptor? = nil
    ) throws {
      try applyBackward(
        batchSize: batchSize, input: input, output: output, outputGradient: outputGradient,
        generatingInputGradient: inputGradient)
      guard let gradient = weightsGradient, let factors = weights?.values(), !factors.isEmpty else { return }
      let values = input.values(samples: batchSize)
      let changes = outputGradient.values(samples: batchSize)
      let size = input.sampleCount
      var result = [Double](repeating: 0, count: factors.count)
      for sample in 0 ..< batchSize {
        for (number, part) in parts.enumerated() {
          let used = part.map { values[sample * size + $0] * factors[$0 % factors.count] }
          let slope = function.slopes(used, changes[sample * parts.count + number])
          for (index, place) in part.enumerated() {
            result[place % factors.count] += slope[index] * values[sample * size + place]
          }
        }
      }
      gradient.setValues(result)
    }
  }
}
