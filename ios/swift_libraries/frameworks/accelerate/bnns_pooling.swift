// Pooling layers: the largest, the average or the length of each window of a picture, and unpooling.
//
// Used by games that run small neural networks on images.
// Uses the layer base class, the padding kinds and array descriptors.
//
// Main parts, in order: pooling kinds, the window walk, forward, backward.

extension BNNS {
  public enum PoolingType {
    case max(indices: UnsafeMutableBufferPointer<Int>? = nil, xDilationStride: Int = 0, yDilationStride: Int = 0)
    case unMax(indices: UnsafeMutableBufferPointer<Int>? = nil, xDilationStride: Int = 0, yDilationStride: Int = 0)
    case average(countIncludesPadding: Bool)
    case l2Norm
    case maxEx(indicesDescriptor: BNNSNDArrayDescriptor? = nil, xDilationStride: Int = 0, yDilationStride: Int = 0)
    case unMaxEx(indicesDescriptor: BNNSNDArrayDescriptor, xDilationStride: Int = 0, yDilationStride: Int = 0)

    public var bnnsPoolingFunction: BNNSPoolingFunction {
      let number: Int
      switch self {
      case .max, .maxEx: number = 0
      case .average: number = 1
      case .l2Norm: number = 2
      case .unMax, .unMaxEx: number = 3
      }
      return foreignValue(number, as: BNNSPoolingFunction.self)
    }

    var dilation: (x: Int, y: Int) {
      switch self {
      case .max(_, let x, let y), .unMax(_, let x, let y), .maxEx(_, let x, let y), .unMaxEx(_, let x, let y):
        return (Swift.max(x, 1), Swift.max(y, 1))
      case .average, .l2Norm: return (1, 1)
      }
    }
  }

  public class PoolingLayer: BNNS.Layer {
    private let type: BNNS.PoolingType
    private let input: (width: Int, height: Int, channels: Int)
    private let output: (width: Int, height: Int, channels: Int)
    private let kernel: (width: Int, height: Int)
    private let stride: (x: Int, y: Int)
    private let before: (x: Int, y: Int)
    private let bias: BNNSNDArrayDescriptor?
    private let activation: BNNS.ActivationFunction

    public convenience init?(
      type poolingType: BNNS.PoolingType, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      bias: BNNSNDArrayDescriptor?, activation: BNNS.ActivationFunction, kernelSize: (width: Int, height: Int),
      stride: (x: Int, y: Int), padding: BNNS.ConvolutionPadding, filterParameters: BNNSFilterParameters? = nil
    ) {
      self.init(
        poolingType, input: imageSize(input), output: imageSize(output), bias: bias, activation: activation,
        kernel: kernelSize, stride: stride, before: padding.before)
    }

    init?(
      _ type: BNNS.PoolingType, input: (width: Int, height: Int, channels: Int),
      output: (width: Int, height: Int, channels: Int), bias: BNNSNDArrayDescriptor?,
      activation: BNNS.ActivationFunction, kernel: (width: Int, height: Int), stride: (x: Int, y: Int),
      before: (x: Int, y: Int)
    ) {
      guard input.channels == output.channels, kernel.width > 0, kernel.height > 0 else { return nil }
      self.type = type
      self.input = input
      self.output = output
      self.bias = bias
      self.activation = activation
      self.kernel = kernel
      self.stride = (Swift.max(stride.x, 1), Swift.max(stride.y, 1))
      self.before = before
      super.init()
    }

    private var reversed: Bool {
      switch type {
      case .unMax, .unMaxEx: return true
      default: return false
      }
    }

    // The positions of the large picture covered by one position of the small one.
    private func window(_ index: Int, small: (width: Int, height: Int, channels: Int),
                        large: (width: Int, height: Int, channels: Int)) -> [Int] {
      let x = index % small.width
      let y = index / small.width % small.height
      let channel = index / (small.width * small.height)
      let dilation = type.dilation
      var result: [Int] = []
      for row in 0 ..< kernel.height {
        let largeRow = y * stride.y - before.y + row * dilation.y
        if largeRow < 0 || largeRow >= large.height { continue }
        for column in 0 ..< kernel.width {
          let largeColumn = x * stride.x - before.x + column * dilation.x
          if largeColumn < 0 || largeColumn >= large.width { continue }
          result.append(largeColumn + large.width * (largeRow + large.height * channel))
        }
      }
      return result
    }

    // The input position that each largest value came from, as the caller kept it.
    private func keptIndices() -> [Int] {
      switch type {
      case .unMax(let indices, _, _): return indices.map { Array($0) } ?? []
      case .unMaxEx(let descriptor, _, _): return descriptor.values().map { Int($0) }
      default: return []
      }
    }

    private func pooled(_ sample: [Double], indices: inout [Int]) -> [Double] {
      let count = output.width * output.height * output.channels
      if reversed {
        var result = [Double](repeating: 0, count: count)
        for (value, place) in zip(sample, keptIndices()) where place >= 0 && place < count { result[place] = value }
        return result
      }
      var result = [Double](repeating: 0, count: count)
      indices = [Int](repeating: 0, count: count)
      for index in 0 ..< count {
        let places = window(index, small: output, large: input)
        guard !places.isEmpty else { continue }
        switch type {
        case .average(let countIncludesPadding):
          let total = places.reduce(0) { $0 + sample[$1] }
          result[index] = total / Double(countIncludesPadding ? kernel.width * kernel.height : places.count)
        case .l2Norm:
          result[index] = places.reduce(0) { $0 + sample[$1] * sample[$1] }.squareRoot()
        default:
          let best = places.max { sample[$0] < sample[$1] }!
          indices[index] = best
          result[index] = sample[best]
        }
      }
      return result
    }

    private func linear(_ sample: [Double], indices: inout [Int]) -> [Double] {
      var result = pooled(sample, indices: &indices)
      if let added = bias?.values(), !added.isEmpty {
        let area = output.width * output.height
        for index in result.indices { result[index] += added[index / area] }
      }
      return result
    }

    public func apply(batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor) throws {
      let values = input.values(samples: batchSize)
      var allIndices: [Int] = []
      let result = eachSample(values, batchSize: batchSize) { sample in
        var indices: [Int] = []
        let pooled = activation.apply(linear(sample, indices: &indices))
        allIndices += indices
        return pooled
      }
      output.setValues(result, samples: batchSize)
      switch type {
      case .max(let kept, _, _):
        if let buffer = kept {
          for (index, value) in allIndices.prefix(buffer.count).enumerated() { buffer[index] = value }
        }
      case .maxEx(let descriptor, _, _):
        descriptor?.setValues(allIndices.map { Double($0) }, samples: batchSize)
      default: break
      }
    }

    public func applyBackward(
      batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      outputGradient: BNNSNDArrayDescriptor, generatingInputGradient inputGradient: BNNSNDArrayDescriptor,
      generatingBiasGradient biasGradient: BNNSNDArrayDescriptor? = nil
    ) throws {
      let values = input.values(samples: batchSize)
      let changes = outputGradient.values(samples: batchSize)
      let inputSize = self.input.width * self.input.height * self.input.channels
      let outputSize = self.output.width * self.output.height * self.output.channels
      var inputResult: [Double] = []
      var biasResult = [Double](repeating: 0, count: self.output.channels)
      let area = self.output.width * self.output.height
      for sample in 0 ..< batchSize {
        let part = Array(values[sample * inputSize ..< (sample + 1) * inputSize])
        var indices: [Int] = []
        let change = activation.gradient(
          linear(part, indices: &indices), Array(changes[sample * outputSize ..< (sample + 1) * outputSize]))
        for index in change.indices { biasResult[index / area] += change[index] }
        inputResult += pooledSlopes(part, change, indices: indices)
      }
      inputGradient.setValues(inputResult, samples: batchSize)
      biasGradient?.setValues(biasResult)
    }

    private func pooledSlopes(_ sample: [Double], _ change: [Double], indices: [Int]) -> [Double] {
      var result = [Double](repeating: 0, count: sample.count)
      if reversed {
        for (index, place) in keptIndices().prefix(sample.count).enumerated() where place < change.count {
          result[index] = change[place]
        }
        return result
      }
      for index in change.indices {
        let places = window(index, small: output, large: input)
        guard !places.isEmpty else { continue }
        switch type {
        case .average(let countIncludesPadding):
          let share = change[index] / Double(countIncludesPadding ? kernel.width * kernel.height : places.count)
          for place in places { result[place] += share }
        case .l2Norm:
          let length = places.reduce(0) { $0 + sample[$1] * sample[$1] }.squareRoot()
          if length > 0 { for place in places { result[place] += change[index] * sample[place] / length } }
        default:
          result[indices[index]] += change[index]
        }
      }
      return result
    }
  }
}
