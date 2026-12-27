// Convolution, transposed convolution and fully connected layers, forward and backward.
//
// Used by games that run or train small neural networks.
// Uses the layer base classes and array descriptors.
//
// Main parts, in order: padding and kinds, the geometry, the convolution layer, the fully connected layer.

extension BNNS {
  public enum ConvolutionPadding {
    case symmetric(x: Int, y: Int)
    case asymmetric(left: Int, right: Int, up: Int, down: Int)

    public static var zero: BNNS.ConvolutionPadding { return .symmetric(x: 0, y: 0) }

    var before: (x: Int, y: Int) {
      switch self {
      case .symmetric(let x, let y): return (x, y)
      case .asymmetric(let left, _, let up, _): return (left, up)
      }
    }
  }

  public enum ConvolutionType {
    case standard
    case transposed
  }
}

// Which output value is fed by which input value through which weight.
struct ConvolutionGeometry {
  var input: (width: Int, height: Int, channels: Int)
  var output: (width: Int, height: Int, channels: Int)
  var kernel: (width: Int, height: Int)
  var stride: (x: Int, y: Int)
  var dilation: (x: Int, y: Int)
  var before: (x: Int, y: Int)
  var groups: Int
  var transposed: Bool

  var weightCount: Int {
    let channels = transposed ? output.channels : input.channels
    let across = transposed ? input.channels : output.channels
    return kernel.width * kernel.height * (channels / groups) * across
  }

  // Calls the body with (output index, input index, weight index).
  func connections(_ body: (Int, Int, Int) -> Void) {
    // A transposed convolution is the forward one walked from its small side.
    let small = transposed ? input : output
    let large = transposed ? output : input
    let perGroup = large.channels / groups
    let smallPerGroup = small.channels / groups
    for channel in 0 ..< small.channels {
      let group = channel / max(smallPerGroup, 1)
      for part in 0 ..< perGroup {
        let largeChannel = group * perGroup + part
        for y in 0 ..< small.height {
          for x in 0 ..< small.width {
            let smallIndex = x + small.width * (y + small.height * channel)
            for row in 0 ..< kernel.height {
              let largeRow = y * stride.y - before.y + row * dilation.y
              if largeRow < 0 || largeRow >= large.height { continue }
              for column in 0 ..< kernel.width {
                let largeColumn = x * stride.x - before.x + column * dilation.x
                if largeColumn < 0 || largeColumn >= large.width { continue }
                let largeIndex = largeColumn + large.width * (largeRow + large.height * largeChannel)
                let weight = column + kernel.width * (row + kernel.height * (part + perGroup * channel))
                if transposed {
                  body(largeIndex, smallIndex, weight)
                } else {
                  body(smallIndex, largeIndex, weight)
                }
              }
            }
          }
        }
      }
    }
  }

  var outputCount: Int { return output.width * output.height * output.channels }
  var inputCount: Int { return input.width * input.height * input.channels }

  func forward(_ values: [Double], weights: [Double], bias: [Double]) -> [Double] {
    var result = [Double](repeating: 0, count: outputCount)
    connections { out, into, weight in result[out] += weights[weight] * values[into] }
    let area = output.width * output.height
    if !bias.isEmpty {
      for index in result.indices { result[index] += bias[index / area] }
    }
    return result
  }

  // Gradients of the input, the weights and the bias from the gradient of the output.
  func backward(
    _ values: [Double], weights: [Double], change: [Double]
  ) -> (input: [Double], weights: [Double], bias: [Double]) {
    var inputChange = [Double](repeating: 0, count: inputCount)
    var weightChange = [Double](repeating: 0, count: weights.count)
    connections { out, into, weight in
      inputChange[into] += weights[weight] * change[out]
      weightChange[weight] += values[into] * change[out]
    }
    var biasChange = [Double](repeating: 0, count: output.channels)
    let area = output.width * output.height
    for index in change.indices { biasChange[index / area] += change[index] }
    return (inputChange, weightChange, biasChange)
  }
}

// Width, height and channels of an image array, missing dimensions counting as one.
func imageSize(_ descriptor: BNNSNDArrayDescriptor) -> (width: Int, height: Int, channels: Int) {
  let size = descriptor.dimensions + [1, 1, 1]
  return (size[0], size[1], size[2])
}

extension BNNS {
  public class ConvolutionLayer: BNNS.UnaryLayer {
    private let geometry: ConvolutionGeometry
    private let weights: BNNSNDArrayDescriptor
    private let bias: BNNSNDArrayDescriptor?
    private let activation: BNNS.ActivationFunction

    public convenience init?(
      type convolutionType: BNNS.ConvolutionType, input: BNNSNDArrayDescriptor, weights: BNNSNDArrayDescriptor,
      output: BNNSNDArrayDescriptor, bias: BNNSNDArrayDescriptor?, padding: BNNS.ConvolutionPadding,
      activation: BNNS.ActivationFunction, groupCount: Int, stride: (x: Int, y: Int),
      dilationStride: (x: Int, y: Int), filterParameters: BNNSFilterParameters? = nil
    ) {
      let size = weights.dimensions + [1, 1, 1, 1]
      let geometry = ConvolutionGeometry(
        input: imageSize(input), output: imageSize(output), kernel: (size[0], size[1]),
        stride: (max(stride.x, 1), max(stride.y, 1)),
        dilation: (max(dilationStride.x, 1), max(dilationStride.y, 1)), before: padding.before,
        groups: max(groupCount, 1), transposed: convolutionType == .transposed)
      self.init(geometry: geometry, weights: weights, bias: bias, activation: activation)
    }

    init?(
      geometry: ConvolutionGeometry, weights: BNNSNDArrayDescriptor, bias: BNNSNDArrayDescriptor?,
      activation: BNNS.ActivationFunction
    ) {
      guard weights.sampleCount == geometry.weightCount, geometry.input.channels % geometry.groups == 0,
        geometry.output.channels % geometry.groups == 0
      else { return nil }
      self.geometry = geometry
      self.weights = weights
      self.bias = bias
      self.activation = activation
      super.init()
    }

    private func linear(_ sample: [Double]) -> [Double] {
      return geometry.forward(sample, weights: weights.values(), bias: bias?.values() ?? [])
    }

    override func compute(_ sample: [Double]) -> [Double] {
      return activation.apply(linear(sample))
    }

    override func slopes(_ sample: [Double], _ outputGradient: [Double]) -> [Double] {
      let change = activation.gradient(linear(sample), outputGradient)
      return geometry.backward(sample, weights: weights.values(), change: change).input
    }

    public func applyBackward(
      batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      outputGradient: BNNSNDArrayDescriptor, generatingInputGradient inputGradient: BNNSNDArrayDescriptor,
      generatingWeightsGradient weightsGradient: BNNSNDArrayDescriptor? = nil,
      generatingBiasGradient biasGradient: BNNSNDArrayDescriptor? = nil
    ) throws {
      let values = input.values(samples: batchSize)
      let changes = outputGradient.values(samples: batchSize)
      let fixedWeights = weights.values()
      let inputSize = geometry.inputCount
      let outputSize = geometry.outputCount
      var inputResult: [Double] = []
      var weightResult = [Double](repeating: 0, count: geometry.weightCount)
      var biasResult = [Double](repeating: 0, count: geometry.output.channels)
      for sample in 0 ..< batchSize {
        let part = Array(values[sample * inputSize ..< (sample + 1) * inputSize])
        let change = activation.gradient(
          linear(part), Array(changes[sample * outputSize ..< (sample + 1) * outputSize]))
        let result = geometry.backward(part, weights: fixedWeights, change: change)
        inputResult += result.input
        for index in weightResult.indices { weightResult[index] += result.weights[index] }
        for index in biasResult.indices { biasResult[index] += result.bias[index] }
      }
      inputGradient.setValues(inputResult, samples: batchSize)
      weightsGradient?.setValues(weightResult)
      biasGradient?.setValues(biasResult)
    }
  }

  public class FullyConnectedLayer: BNNS.ConvolutionLayer {
    public convenience init?(
      input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, weights: BNNSNDArrayDescriptor,
      bias: BNNSNDArrayDescriptor?, activation: BNNS.ActivationFunction,
      filterParameters: BNNSFilterParameters? = nil
    ) {
      // Each output is a one by one convolution over all the inputs as channels.
      let geometry = ConvolutionGeometry(
        input: (1, 1, input.sampleCount), output: (1, 1, output.sampleCount), kernel: (1, 1), stride: (1, 1),
        dilation: (1, 1), before: (0, 0), groups: 1, transposed: false)
      self.init(geometry: geometry, weights: weights, bias: bias, activation: activation)
    }
  }
}
