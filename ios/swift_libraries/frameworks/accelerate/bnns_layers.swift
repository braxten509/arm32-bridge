// The base classes of neural network layers, and the activation, permute and Gram layers.
//
// Used by games that run small neural networks layer by layer.
// Uses the array descriptors and activation functions.
//
// Main parts, in order: errors, base layers, activation, permute, Gram matrix.

extension BNNS {
  public enum Error: Swift.Error {
    case layerApplyFail
    case unableToCreateLayer
    case arrayDescriptorInvalidData
    case optimizerStepFail
  }

  public enum LearningPhase {
    case training
    case inference
  }

  public class Layer {
    public final let bnnsFilter: BNNSFilter
    private let marker: UnsafeMutableRawPointer

    // The C handle is only an identity here; the work is done by the Swift layer.
    init() {
      marker = UnsafeMutableRawPointer.allocate(byteCount: 1, alignment: 1)
      bnnsFilter = foreignValue(Int(bitPattern: marker), as: BNNSFilter.self)
    }

    deinit { marker.deallocate() }
  }

  public class UnaryLayer: BNNS.Layer {
    override init() { super.init() }

    func compute(_ sample: [Double]) -> [Double] { return sample }

    func slopes(_ sample: [Double], _ outputGradient: [Double]) -> [Double] { return outputGradient }

    public func apply(batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor) throws {
      guard input.data != nil, output.data != nil else { throw BNNS.Error.arrayDescriptorInvalidData }
      let values = input.values(samples: batchSize)
      output.setValues(eachSample(values, batchSize: batchSize, compute), samples: batchSize)
    }

    public func applyBackward(
      batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      outputGradient: BNNSNDArrayDescriptor, generatingInputGradient inputGradient: BNNSNDArrayDescriptor
    ) throws {
      guard input.data != nil, inputGradient.data != nil else { throw BNNS.Error.arrayDescriptorInvalidData }
      let values = input.values(samples: batchSize)
      let changes = outputGradient.values(samples: batchSize)
      let size = input.sampleCount
      let outputSize = output.sampleCount
      var result: [Double] = []
      for sample in 0 ..< batchSize {
        result += slopes(
          Array(values[sample * size ..< (sample + 1) * size]),
          Array(changes[sample * outputSize ..< (sample + 1) * outputSize]))
      }
      inputGradient.setValues(result, samples: batchSize)
    }
  }

  public class BinaryLayer: BNNS.Layer {
    override init() { super.init() }

    func compute(_ first: [Double], _ second: [Double]) -> [Double] { return first }

    func slopes(_ first: [Double], _ second: [Double], _ change: [Double]) -> ([Double], [Double]) {
      return (change, second.map { _ in 0 })
    }

    public func apply(
      batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor
    ) throws {
      var result: [Double] = []
      let first = inputA.values(samples: batchSize)
      let second = inputB.values(samples: batchSize)
      let firstSize = inputA.sampleCount
      let secondSize = inputB.sampleCount
      for sample in 0 ..< batchSize {
        result += compute(
          Array(first[sample * firstSize ..< (sample + 1) * firstSize]),
          Array(second[sample * secondSize ..< (sample + 1) * secondSize]))
      }
      output.setValues(result, samples: batchSize)
    }

    public func applyBackward(
      batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      outputGradient: BNNSNDArrayDescriptor, generatingInputAGradient inputAGradient: BNNSNDArrayDescriptor,
      generatingInputBGradient inputBGradient: BNNSNDArrayDescriptor
    ) throws {
      let first = inputA.values(samples: batchSize)
      let second = inputB.values(samples: batchSize)
      let changes = outputGradient.values(samples: batchSize)
      let firstSize = inputA.sampleCount
      let secondSize = inputB.sampleCount
      let outputSize = output.sampleCount
      var firstResult: [Double] = []
      var secondResult: [Double] = []
      for sample in 0 ..< batchSize {
        let parts = slopes(
          Array(first[sample * firstSize ..< (sample + 1) * firstSize]),
          Array(second[sample * secondSize ..< (sample + 1) * secondSize]),
          Array(changes[sample * outputSize ..< (sample + 1) * outputSize]))
        firstResult += parts.0
        secondResult += parts.1
      }
      inputAGradient.setValues(firstResult, samples: batchSize)
      inputBGradient.setValues(secondResult, samples: batchSize)
    }
  }

  public class ActivationLayer: BNNS.UnaryLayer {
    private let function: BNNS.ActivationFunction
    private let parts: [[Int]]?

    public convenience init?(
      function activationFunction: BNNS.ActivationFunction, input: BNNSNDArrayDescriptor,
      output: BNNSNDArrayDescriptor, filterParameters: BNNSFilterParameters? = nil
    ) {
      self.init(activationFunction, parts: nil, input: input, output: output)
    }

    init?(
      _ function: BNNS.ActivationFunction, parts: [[Int]]?, input: BNNSNDArrayDescriptor,
      output: BNNSNDArrayDescriptor
    ) {
      guard input.sampleCount == output.sampleCount else { return nil }
      self.function = function
      self.parts = parts
      super.init()
    }

    override func compute(_ sample: [Double]) -> [Double] {
      guard let parts = parts else { return function.apply(sample) }
      var result = sample
      for part in parts {
        for (place, value) in zip(part, function.apply(part.map { sample[$0] })) { result[place] = value }
      }
      return result
    }

    override func slopes(_ sample: [Double], _ outputGradient: [Double]) -> [Double] {
      guard let parts = parts else { return function.gradient(sample, outputGradient) }
      var result = sample
      for part in parts {
        let changes = function.gradient(part.map { sample[$0] }, part.map { outputGradient[$0] })
        for (place, value) in zip(part, changes) { result[place] = value }
      }
      return result
    }
  }

  public static func applyActivation(
    activation: BNNS.ActivationFunction, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    batchSize: Int, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    guard let layer = ActivationLayer(function: activation, input: input, output: output) else {
      throw BNNS.Error.unableToCreateLayer
    }
    try layer.apply(batchSize: batchSize, input: input, output: output)
  }

  public static func applyActivation(
    activation: BNNS.ActivationFunction, axes: [Int], input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    batchSize: Int, filterParameters: BNNSFilterParameters? = nil
  ) throws {
    guard let layer = ActivationLayer(function: activation, axes: axes, input: input, output: output) else {
      throw BNNS.Error.unableToCreateLayer
    }
    try layer.apply(batchSize: batchSize, input: input, output: output)
  }

  public class PermuteLayer: BNNS.UnaryLayer {
    // For every output position, the input position it takes.
    private let map: [Int]

    public convenience init?(
      input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, permutation: [Int],
      filterParameters: BNNSFilterParameters? = nil
    ) {
      let from = input.dimensions
      guard permutation.sorted() == Array(from.indices), input.sampleCount == output.sampleCount else { return nil }
      let to = permutation.map { from[$0] }
      let map = (0 ..< product(to)).map { index -> Int in
        let place = coordinates(of: index, in: to)
        var original = from
        for (axis, source) in permutation.enumerated() { original[source] = place[axis] }
        return offset(of: original, in: from)
      }
      self.init(map: map)
    }

    init(map: [Int]) {
      self.map = map
      super.init()
    }

    override func compute(_ sample: [Double]) -> [Double] {
      return map.map { sample[$0] }
    }

    override func slopes(_ sample: [Double], _ outputGradient: [Double]) -> [Double] {
      var result = sample
      for (index, place) in map.enumerated() { result[place] = outputGradient[index] }
      return result
    }
  }

  public class GramLayer: BNNS.UnaryLayer {
    private let area: Int
    private let channels: Int
    private let alpha: Double

    public convenience init?(
      input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, alpha: Float,
      filterParameters: BNNSFilterParameters? = nil
    ) {
      let dimensions = input.dimensions
      guard dimensions.count >= 2 else { return nil }
      let channels = dimensions[dimensions.count - 1]
      guard output.sampleCount == channels * channels else { return nil }
      self.init(area: input.sampleCount / channels, channels: channels, alpha: Double(alpha))
    }

    init(area: Int, channels: Int, alpha: Double) {
      self.area = area
      self.channels = channels
      self.alpha = alpha
      super.init()
    }

    override func compute(_ sample: [Double]) -> [Double] {
      var result = [Double](repeating: 0, count: channels * channels)
      for first in 0 ..< channels {
        for second in 0 ..< channels {
          var total = 0.0
          for index in 0 ..< area { total += sample[first * area + index] * sample[second * area + index] }
          result[first + second * channels] = alpha * total
        }
      }
      return result
    }

    override func slopes(_ sample: [Double], _ outputGradient: [Double]) -> [Double] {
      var result = [Double](repeating: 0, count: sample.count)
      for channel in 0 ..< channels {
        for other in 0 ..< channels {
          let change = alpha * (outputGradient[channel + other * channels] + outputGradient[other + channel * channels])
          for index in 0 ..< area { result[channel * area + index] += change * sample[other * area + index] }
        }
      }
      return result
    }
  }
}

extension BNNS.ActivationLayer {
  public convenience init?(
    function activationFunction: BNNS.ActivationFunction, axes: [Int], input: BNNSNDArrayDescriptor,
    output: BNNSNDArrayDescriptor, filterParameters: BNNSFilterParameters? = nil
  ) {
    self.init(activationFunction, parts: groups(of: input.dimensions, along: axes), input: input, output: output)
  }
}

// Runs a sample function over each sample of a batch.
func eachSample(_ values: [Double], batchSize: Int, _ compute: ([Double]) -> [Double]) -> [Double] {
  let size = values.count / max(batchSize, 1)
  var result: [Double] = []
  for sample in 0 ..< batchSize { result += compute(Array(values[sample * size ..< (sample + 1) * size])) }
  return result
}
