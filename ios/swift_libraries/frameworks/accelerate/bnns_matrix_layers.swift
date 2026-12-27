// Matrix multiplication of array descriptors, as single calls and as a layer, and the embedding layer.
//
// Used by games that run neural networks.
// Uses the index math and array descriptors.
//
// Main parts, in order: the matrix view, multiplying, the layer, embedding.

import Foundation

// A stack of matrices read from the values of one sample.
struct MatrixStack {
  var rows: Int
  var columns: Int
  var count: Int
  private let rowStep: Int
  private let columnStep: Int
  private let matrixStep: Int

  init(_ descriptor: BNNSNDArrayDescriptor, transposed: Bool) {
    let size = descriptor.dimensions
    let layout = descriptor.shape.parts.layout.number
    let first = size.first ?? 1
    let second = size.count > 1 ? size[1] : 1
    var rows = first
    var columns = second
    var rowStep = 1
    var columnStep = first
    var matrixStep = first * second
    var count = size.dropFirst(2).reduce(1, *)
    if layout == 0x20000 {
      (rows, columns, rowStep, columnStep) = (second, first, first, 1)
    } else if layout & 0xffff == 0x8001 && size.count > 2 {
      // The last two dimensions hold the matrix, the ones before them count the matrices.
      let before = size.dropLast(2).reduce(1, *)
      (rows, columns) = (size[size.count - 2], size[size.count - 1])
      (rowStep, columnStep, matrixStep, count) = (before, before * rows, 1, before)
    }
    if transposed {
      (rows, columns) = (columns, rows)
      (rowStep, columnStep) = (columnStep, rowStep)
    }
    self.rows = rows
    self.columns = columns
    self.count = max(count, 1)
    self.rowStep = rowStep
    self.columnStep = columnStep
    self.matrixStep = matrixStep
  }

  func place(_ matrix: Int, _ row: Int, _ column: Int) -> Int {
    return (matrix % count) * matrixStep + row * rowStep + column * columnStep
  }
}

// Adds scale times the product of one pair of matrices into the output values.
private func addProduct(
  _ first: [Double], _ left: MatrixStack, _ second: [Double], _ right: MatrixStack,
  into result: inout [Double], _ target: MatrixStack, scale: Double
) {
  let inner = min(left.columns, right.rows)
  for matrix in 0 ..< target.count {
    for row in 0 ..< min(target.rows, left.rows) {
      for column in 0 ..< min(target.columns, right.columns) {
        var total = 0.0
        for index in 0 ..< inner {
          total += first[left.place(matrix, row, index)] * second[right.place(matrix, index, column)]
        }
        result[target.place(matrix, row, column)] += scale * total
      }
    }
  }
}

// Adds to each factor how much it changes when the product has to change by the given amounts.
private func addSlopes(
  _ changes: [Double], _ target: MatrixStack, _ first: [Double], _ left: MatrixStack, _ second: [Double],
  _ right: MatrixStack, scale: Double, firstSlopes: inout [Double], secondSlopes: inout [Double]
) {
  for matrix in 0 ..< target.count {
    for row in 0 ..< min(target.rows, left.rows) {
      for column in 0 ..< min(target.columns, right.columns) {
        let change = scale * changes[target.place(matrix, row, column)]
        for index in 0 ..< min(left.columns, right.rows) {
          let leftPlace = left.place(matrix, row, index)
          let rightPlace = right.place(matrix, index, column)
          firstSlopes[leftPlace] += change * second[rightPlace]
          secondSlopes[rightPlace] += change * first[leftPlace]
        }
      }
    }
  }
}

extension BNNS {
  public static func matrixMultiplicationWorkspaceSize(
    inputA: BNNSNDArrayDescriptor, transposed firstTransposed: Bool, inputB: BNNSNDArrayDescriptor,
    transposed secondTransposed: Bool, output: BNNSNDArrayDescriptor, alpha: Float,
    filterParameters: BNNSFilterParameters? = nil
  ) -> Int? {
    let left = MatrixStack(inputA, transposed: firstTransposed)
    let right = MatrixStack(inputB, transposed: secondTransposed)
    let target = MatrixStack(output, transposed: false)
    guard left.columns == right.rows, target.rows == left.rows, target.columns == right.columns else { return nil }
    return 0
  }

  public static func applyMatrixMultiplication(
    inputA: BNNSNDArrayDescriptor, transposed firstTransposed: Bool, inputB: BNNSNDArrayDescriptor,
    transposed secondTransposed: Bool, output: BNNSNDArrayDescriptor, alpha: Float,
    workspace: UnsafeMutableRawBufferPointer?, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    let size = matrixMultiplicationWorkspaceSize(
      inputA: inputA, transposed: firstTransposed, inputB: inputB, transposed: secondTransposed, output: output,
          alpha: alpha)
    guard size != nil else { throw BNNS.Error.layerApplyFail }
    var result = [Double](repeating: 0, count: output.sampleCount)
    addProduct(
      inputA.values(), MatrixStack(inputA, transposed: firstTransposed), inputB.values(),
      MatrixStack(inputB, transposed: secondTransposed), into: &result, MatrixStack(output, transposed: false),
      scale: Double(alpha))
    output.setValues(result)
  }

  public class BroadcastMatrixMultiplyLayer: BNNS.Layer {
    private let firstTransposed: Bool
    private let secondTransposed: Bool
    private let firstHoldsWeights: Bool
    private let secondHoldsWeights: Bool
    private let alpha: Double
    private let accumulates: Bool
    private let quadratic: Bool

    public convenience init?(
      inputA: BNNSNDArrayDescriptor, transposed firstTransposed: Bool, isWeights aIsWeights: Bool,
      inputB: BNNSNDArrayDescriptor, transposed secondTransposed: Bool, isWeights bIsWeights: Bool,
      output: BNNSNDArrayDescriptor, alpha: Float, accumulatesToOutput: Bool, isQuadratic: Bool,
      filterParameters: BNNSFilterParameters? = nil
    ) {
      let left = MatrixStack(inputA, transposed: firstTransposed)
      let right = MatrixStack(isQuadratic ? inputA : inputB, transposed: secondTransposed)
      guard left.columns == right.rows else { return nil }
      self.init(
        transposes: (firstTransposed, secondTransposed), weights: (aIsWeights, bIsWeights), alpha: Double(alpha),
        accumulates: accumulatesToOutput, quadratic: isQuadratic)
    }

    init(transposes: (Bool, Bool), weights: (Bool, Bool), alpha: Double, accumulates: Bool, quadratic: Bool) {
      (firstTransposed, secondTransposed) = transposes
      (firstHoldsWeights, secondHoldsWeights) = weights
      self.alpha = alpha
      self.accumulates = accumulates
      self.quadratic = quadratic
      super.init()
    }

    // The values of one sample of an input; weights are shared by all samples.
    private func sample(_ values: [Double], _ index: Int, _ size: Int, shared: Bool) -> [Double] {
      let start = shared ? 0 : index * size
      return Array(values[start ..< start + size])
    }

    public func apply(
      batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor
    ) throws {
      let second = quadratic ? inputA : inputB
      let secondShared = quadratic ? firstHoldsWeights : secondHoldsWeights
      let first = inputA.values(samples: firstHoldsWeights ? 1 : batchSize)
      let other = second.values(samples: secondShared ? 1 : batchSize)
      let before = accumulates ? output.values(samples: batchSize) : []
      let size = output.sampleCount
      var all: [Double] = []
      for index in 0 ..< batchSize {
        var result = accumulates
          ? sample(before, index, size, shared: false) : [Double](repeating: 0, count: size)
        addProduct(
          sample(first, index, inputA.sampleCount, shared: firstHoldsWeights), MatrixStack(inputA,
              transposed: firstTransposed),
          sample(other, index, second.sampleCount, shared: secondShared),
          MatrixStack(second, transposed: secondTransposed), into: &result, MatrixStack(output, transposed: false),
          scale: alpha)
        all += result
      }
      output.setValues(all, samples: batchSize)
    }

    public func applyBackward(
      batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      outputGradient: BNNSNDArrayDescriptor, generatingInputAGradient inputAGradient: BNNSNDArrayDescriptor,
      generatingInputBGradient inputBGradient: BNNSNDArrayDescriptor
    ) throws {
      let second = quadratic ? inputA : inputB
      let secondShared = quadratic ? firstHoldsWeights : secondHoldsWeights
      let first = inputA.values(samples: firstHoldsWeights ? 1 : batchSize)
      let other = second.values(samples: secondShared ? 1 : batchSize)
      let changes = outputGradient.values(samples: batchSize)
      var allFirst = [Double](repeating: 0, count: first.count)
      var allSecond = [Double](repeating: 0, count: other.count)
      for index in 0 ..< batchSize {
        var firstSlopes = [Double](repeating: 0, count: inputA.sampleCount)
        var secondSlopes = [Double](repeating: 0, count: second.sampleCount)
        addSlopes(
          sample(changes, index, output.sampleCount, shared: false), MatrixStack(output, transposed: false),
          sample(first, index, inputA.sampleCount, shared: firstHoldsWeights), MatrixStack(inputA,
              transposed: firstTransposed),
          sample(other, index, second.sampleCount, shared: secondShared),
          MatrixStack(second, transposed: secondTransposed), scale: alpha, firstSlopes: &firstSlopes,
          secondSlopes: &secondSlopes)
        let firstStart = firstHoldsWeights ? 0 : index * inputA.sampleCount
        for (place, value) in firstSlopes.enumerated() { allFirst[firstStart + place] += value }
        let secondStart = secondShared ? 0 : index * second.sampleCount
        for (place, value) in secondSlopes.enumerated() { allSecond[secondStart + place] += value }
      }
      if quadratic { allFirst = zip(allFirst, allSecond).map { $0 + $1 } }
      inputAGradient.setValues(allFirst, samples: firstHoldsWeights ? 1 : batchSize)
      inputBGradient.setValues(quadratic ? allFirst : allSecond, samples: secondShared ? 1 : batchSize)
    }
  }

  public class EmbeddingLayer: BNNS.Layer {
    private let dictionary: BNNSNDArrayDescriptor
    private let paddingIndex: Int
    private let maximumNorm: Double
    private let power: Double
    private let scalesByFrequency: Bool

    public convenience init?(
      input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, dictionary: BNNSNDArrayDescriptor,
      paddingIndex: Int, maximumNorm: Float, normType: BNNS.Norm, scalesGradientByFrequency: Bool,
      filterParameters: BNNSFilterParameters? = nil
    ) {
      let width = dictionary.dimensions.first ?? 0
      guard width > 0, output.sampleCount == input.sampleCount * width else { return nil }
      self.init(
        dictionary: dictionary, paddingIndex: paddingIndex, maximumNorm: Double(maximumNorm),
        power: Double(normType.rawValue), scalesByFrequency: scalesGradientByFrequency)
    }

    init(
      dictionary: BNNSNDArrayDescriptor, paddingIndex: Int, maximumNorm: Double, power: Double,
      scalesByFrequency: Bool
    ) {
      self.dictionary = dictionary
      self.paddingIndex = paddingIndex
      self.maximumNorm = maximumNorm
      self.power = power
      self.scalesByFrequency = scalesByFrequency
      super.init()
    }

    private func length(_ entry: ArraySlice<Double>) -> Double {
      if power.isInfinite { return entry.reduce(0) { max($0, abs($1)) } }
      return pow(entry.reduce(0) { $0 + pow(abs($1), power) }, 1 / power)
    }

    public func apply(batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor) throws {
      guard input.data != nil, output.data != nil, dictionary.data != nil else {
        throw BNNS.Error.arrayDescriptorInvalidData
      }
      let width = dictionary.dimensions[0]
      var entries = dictionary.values()
      var shortened = false
      var result: [Double] = []
      for number in input.values(samples: batchSize).map({ Int($0) }) {
        guard number >= 0, (number + 1) * width <= entries.count else { throw BNNS.Error.layerApplyFail }
        let range = number * width ..< (number + 1) * width
        // Entries longer than allowed are shortened in the dictionary itself.
        if maximumNorm > 0 {
          let size = length(entries[range])
          if size > maximumNorm {
            for place in range { entries[place] *= maximumNorm / size }
            shortened = true
          }
        }
        result += entries[range]
      }
      if shortened { dictionary.setValues(entries) }
      output.setValues(result, samples: batchSize)
    }

    public func applyBackward(
      batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      outputGradient: BNNSNDArrayDescriptor, generatingWeightsGradient weightsGradient: BNNSNDArrayDescriptor
    ) throws {
      let width = dictionary.dimensions[0]
      let numbers = input.values(samples: batchSize).map { Int($0) }
      let changes = outputGradient.values(samples: batchSize)
      var uses: [Int: Int] = [:]
      for number in numbers { uses[number, default: 0] += 1 }
      var result = [Double](repeating: 0, count: dictionary.sampleCount)
      for (index, number) in numbers.enumerated() where number != paddingIndex {
        guard number >= 0, (number + 1) * width <= result.count else { throw BNNS.Error.layerApplyFail }
        let share = scalesByFrequency ? 1 / Double(uses[number] ?? 1) : 1
        for part in 0 ..< width { result[number * width + part] += changes[index * width + part] * share }
      }
      weightsGradient.setValues(result)
    }
  }
}
