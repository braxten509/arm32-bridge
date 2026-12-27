// Graph layers: matrix multiplication, convolution, pooling, softmax and the normalizations.
//
// Used by games that build graphs.
// Uses the graph values. Images are batch, channels, then the picture's own dimensions.
//
// Main parts, in order: multiplication, window padding, convolution, pooling, softmax, normalization.

import Foundation

// The zeros added before and after one picture dimension.
private func edges(
  _ padding: BNNSGraph.Builder.ConvolutionPadding, axis: Int, input: Int, reach: Int, stride: Int,
  ceiling: Bool
) -> (before: Int, after: Int) {
  switch padding {
  case .valid:
    // Rounding up lets the last window hang over the end.
    let extra = ceiling ? (stride - (input - reach) % stride) % stride : 0
    return (0, extra)
  case .custom(let amounts):
    let before = 2 * axis < amounts.count ? amounts[2 * axis] : 0
    let after = 2 * axis + 1 < amounts.count ? amounts[2 * axis + 1] : before
    let extra = ceiling ? (stride - (input + before + after - reach) % stride) % stride : 0
    return (before, after + extra)
  case .same, .lower:
    let output = (input + stride - 1) / stride
    let total = Swift.max((output - 1) * stride + reach - input, 0)
    if padding == .lower { return (total - total / 2, total / 2) }
    return (total / 2, total - total / 2)
  }
}

// One convolution: which input place meets which kernel place for every output place.
private struct Window {
  var input: [Int]
  var kernel: [Int]
  var strides: [Int]
  var dilations: [Int]
  var before: [Int]
  var output: [Int]

  init(
    input: [Int], kernel: [Int], strides: [Int], dilations: [Int], padding: BNNSGraph.Builder.ConvolutionPadding,
    ceiling: Bool
  ) {
    self.input = input
    self.kernel = kernel
    self.strides = input.indices.map { $0 < strides.count ? Swift.max(strides[$0], 1) : 1 }
    self.dilations = input.indices.map { $0 < dilations.count ? Swift.max(dilations[$0], 1) : 1 }
    var before: [Int] = []
    var output: [Int] = []
    for axis in input.indices {
      let reach = self.dilations[axis] * (kernel[axis] - 1) + 1
      let added = edges(
        padding, axis: axis, input: input[axis], reach: reach, stride: self.strides[axis], ceiling: ceiling)
      before.append(added.before)
      output.append(Swift.max((input[axis] + added.before + added.after - reach) / self.strides[axis] + 1, 0))
    }
    self.before = before
    self.output = output
  }

  // The input position under a kernel position, or nothing outside the picture.
  func source(_ at: [Int], _ part: [Int]) -> Int? {
    var result = 0
    for axis in input.indices {
      let place = at[axis] * strides[axis] - before[axis] + part[axis] * dilations[axis]
      if place < 0 || place >= input[axis] { return nil }
      result = result * input[axis] + place
    }
    return result
  }
}

extension BNNSGraph.Builder.Tensor {
  private func multiplied(
    _ transpose: Bool, _ other: GraphNode, _ transposeOther: Bool, _ bias: GraphNode?
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step([other] + (bias.map { [$0] } ?? [])) { inputs in
      let result = try matrixProduct(
        inputs[0], transpose: transpose, inputs[1], transpose: transposeOther)
      return inputs.count > 2 ? combine([result, inputs[2]]) { $0[0] + $0[1] } : result
    }
  }

  public func matmul(
    transpose: Bool = false, other: some BNNSGraph.Builder.OperationParameter<T>, transposeOther: Bool = false,
    bias: some BNNSGraph.Builder.OperationParameter<T>
  ) -> BNNSGraph.Builder.Tensor<T> {
    return multiplied(
      transpose, other.graphBuilderTensor(builder).node, transposeOther, bias.graphBuilderTensor(builder).node)
  }

  public func matmul(
    transpose: Bool = false, other: some BNNSGraph.Builder.OperationParameter<T>, transposeOther: Bool = false
  ) -> BNNSGraph.Builder.Tensor<T> {
    return multiplied(transpose, other.graphBuilderTensor(builder).node, transposeOther, nil)
  }

  // Weights are outputs by inputs.
  public func linear(
    weight: some BNNSGraph.Builder.OperationParameter<T>, bias: some BNNSGraph.Builder.OperationParameter<T>
  ) -> BNNSGraph.Builder.Tensor<T> {
    return multiplied(false, weight.graphBuilderTensor(builder).node, true, bias.graphBuilderTensor(builder).node)
  }

  public func linear(weight: some BNNSGraph.Builder.OperationParameter<T>) -> BNNSGraph.Builder.Tensor<T> {
    return multiplied(false, weight.graphBuilderTensor(builder).node, true, nil)
  }

  private func convolved(
    _ weight: GraphNode, _ bias: GraphNode?, _ strides: [Int], _ padding: BNNSGraph.Builder.ConvolutionPadding,
    _ dilations: [Int]?, _ groupCount: Int
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step([weight] + (bias.map { [$0] } ?? [])) { inputs in
      let x = inputs[0]
      let w = inputs[1]
      guard x.shape.count >= 3, w.shape.count == x.shape.count else { throw BNNSGraph.Error.unableToExecute }
      let picture = Array(x.shape.dropFirst(2))
      let kernel = Array(w.shape.dropFirst(2))
      let window = Window(
        input: picture, kernel: kernel, strides: strides, dilations: dilations ?? [], padding: padding,
        ceiling: false)
      let groups = Swift.max(groupCount, 1)
      let (batch, channels, filters, perGroup) = (x.shape[0], x.shape[1], w.shape[0], w.shape[1])
      guard perGroup * groups == channels else { throw BNNSGraph.Error.unableToExecute }
      let area = picture.reduce(1, *)
      let spots = window.output.reduce(1, *)
      let size = kernel.reduce(1, *)
      var result = [Double](repeating: 0, count: batch * filters * spots)
      for spot in 0 ..< spots {
        let at = rowPlace(spot, window.output)
        for part in 0 ..< size {
          guard let source = window.source(at, rowPlace(part, kernel)) else { continue }
          for member in 0 ..< batch {
            for filter in 0 ..< filters {
              let first = filter / Swift.max(filters / groups, 1) * perGroup
              var total = 0.0
              for channel in 0 ..< perGroup {
                total += w.values[(filter * perGroup + channel) * size + part]
                  * x.values[(member * channels + first + channel) * area + source]
              }
              result[(member * filters + filter) * spots + spot] += total
            }
          }
        }
      }
      if inputs.count > 2 {
        for index in result.indices { result[index] += inputs[2].values[index / spots % filters] }
      }
      return GraphValue([batch, filters] + window.output, result)
    }
  }

  public func conv(
    weight: some BNNSGraph.Builder.OperationParameter<T>, strides: [Int],
    padding: BNNSGraph.Builder.ConvolutionPadding, dilations: [Int]? = nil, groupCount: Int = 1
  ) -> BNNSGraph.Builder.Tensor<T> {
    return convolved(weight.graphBuilderTensor(builder).node, nil, strides, padding, dilations, groupCount)
  }

  public func conv(
    weight: some BNNSGraph.Builder.OperationParameter<T>, strides: [Int],
    bias: some BNNSGraph.Builder.OperationParameter<T>, padding: BNNSGraph.Builder.ConvolutionPadding,
    dilations: [Int]? = nil, groupCount: Int = 1
  ) -> BNNSGraph.Builder.Tensor<T> {
    return convolved(
      weight.graphBuilderTensor(builder).node, bias.graphBuilderTensor(builder).node, strides, padding, dilations,
      groupCount)
  }

  private func unconvolved(
    _ weight: GraphNode, _ bias: GraphNode?, _ strides: [Int], _ padding: BNNSGraph.Builder.ConvolutionPadding,
    _ outputPadding: [Int]?, _ dilations: [Int]?, _ groupCount: Int
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step([weight] + (bias.map { [$0] } ?? [])) { inputs in
      let x = inputs[0]
      let w = inputs[1]
      guard x.shape.count >= 3, w.shape.count == x.shape.count else { throw BNNSGraph.Error.unableToExecute }
      let picture = Array(x.shape.dropFirst(2))
      let kernel = Array(w.shape.dropFirst(2))
      let groups = Swift.max(groupCount, 1)
      let (batch, channels, perGroup) = (x.shape[0], x.shape[1], w.shape[1])
      let filters = perGroup * groups
      let steps = picture.indices.map { $0 < strides.count ? Swift.max(strides[$0], 1) : 1 }
      let gaps = picture.indices.map { $0 < (dilations?.count ?? 0) ? Swift.max(dilations![$0], 1) : 1 }
      var before: [Int] = []
      var large: [Int] = []
      for axis in picture.indices {
        let reach = gaps[axis] * (kernel[axis] - 1) + 1
        let full = (picture[axis] - 1) * steps[axis] + reach
        var added = (before: 0, after: 0)
        switch padding {
        case .valid: break
        case .custom:
          added = edges(padding, axis: axis, input: 0, reach: 0, stride: 1, ceiling: false)
        case .same, .lower:
          let total = Swift.max(full - picture[axis] * steps[axis], 0)
          added = padding == .lower ? (total - total / 2, total / 2) : (total / 2, total - total / 2)
        }
        let extra = axis < (outputPadding?.count ?? 0) ? outputPadding![axis] : 0
        before.append(added.before)
        large.append(Swift.max(full - added.before - added.after + extra, 0))
      }
      let area = picture.reduce(1, *)
      let spots = large.reduce(1, *)
      let size = kernel.reduce(1, *)
      var result = [Double](repeating: 0, count: batch * filters * spots)
      for spot in 0 ..< area {
        let at = rowPlace(spot, picture)
        for part in 0 ..< size {
          let offsets = rowPlace(part, kernel)
          let target = picture.indices.map { at[$0] * steps[$0] - before[$0] + offsets[$0] * gaps[$0] }
          if zip(target, large).contains(where: { $0.0 < 0 || $0.0 >= $0.1 }) { continue }
          let into = rowOffset(target, large)
          for member in 0 ..< batch {
            for channel in 0 ..< channels {
              let first = channel / Swift.max(channels / groups, 1) * perGroup
              let value = x.values[(member * channels + channel) * area + spot]
              for filter in 0 ..< perGroup {
                result[(member * filters + first + filter) * spots + into] +=
                  value * w.values[(channel * perGroup + filter) * size + part]
              }
            }
          }
        }
      }
      if inputs.count > 2 {
        for index in result.indices { result[index] += inputs[2].values[index / spots % filters] }
      }
      return GraphValue([batch, filters] + large, result)
    }
  }

  public func convTranspose(
    weight: some BNNSGraph.Builder.OperationParameter<T>, strides: [Int],
    padding: BNNSGraph.Builder.ConvolutionPadding, outputPaddingValues: [Int]? = nil, dilations: [Int]? = nil,
    groupCount: Int = 1
  ) -> BNNSGraph.Builder.Tensor<T> {
    return unconvolved(
      weight.graphBuilderTensor(builder).node, nil, strides, padding, outputPaddingValues, dilations, groupCount)
  }

  public func convTranspose(
    weight: some BNNSGraph.Builder.OperationParameter<T>, strides: [Int],
    bias: some BNNSGraph.Builder.OperationParameter<T>, padding: BNNSGraph.Builder.ConvolutionPadding,
    outputPaddingValues: [Int]? = nil, dilations: [Int]? = nil, groupCount: Int = 1
  ) -> BNNSGraph.Builder.Tensor<T> {
    return unconvolved(
      weight.graphBuilderTensor(builder).node, bias.graphBuilderTensor(builder).node, strides, padding,
      outputPaddingValues, dilations, groupCount)
  }

  public func pooling(
    _ function: BNNSGraph.Builder.PoolingFunction, kernelSize: [Int], strides: [Int],
    padding: BNNSGraph.Builder.PoolingPadding, ceilingMode: BNNSGraph.Builder.CeilingMode
  ) -> BNNSGraph.Builder.Tensor<T> {
    return apply { x in
      guard x.shape.count >= 3, kernelSize.count == x.shape.count - 2 else {
        throw BNNSGraph.Error.unableToExecute
      }
      let picture = Array(x.shape.dropFirst(2))
      let window = Window(
        input: picture, kernel: kernelSize, strides: strides, dilations: [], padding: padding,
        ceiling: ceilingMode == .ceiling)
      let planes = x.shape[0] * x.shape[1]
      let area = picture.reduce(1, *)
      let spots = window.output.reduce(1, *)
      let size = kernelSize.reduce(1, *)
      var result = [Double](repeating: 0, count: planes * spots)
      for spot in 0 ..< spots {
        let at = rowPlace(spot, window.output)
        let sources = (0 ..< size).compactMap { window.source(at, rowPlace($0, kernelSize)) }
        for plane in 0 ..< planes {
          let values = sources.map { x.values[plane * area + $0] }
          let value: Double
          switch function {
          case .max: value = values.max() ?? 0
          case .l2Norm: value = values.reduce(0) { $0 + $1 * $1 }.squareRoot()
          case .average(let includePadding):
            let parts = includePadding ? size : values.count
            value = values.reduce(0, +) / Double(Swift.max(parts, 1))
          }
          result[plane * spots + spot] = value
        }
      }
      return GraphValue([x.shape[0], x.shape[1]] + window.output, result)
    }
  }

  public func softmax(axis: Int) -> BNNSGraph.Builder.Tensor<T> {
    return apply { alongAxis($0, axis, softmaxValues) }
  }

  public func logSoftmax(axis: Int) -> BNNSGraph.Builder.Tensor<T> {
    return apply { value in
      alongAxis(value, axis) { line in
        let total = BNNS.ReductionFunction.logSumExp.value(line)
        return line.map { $0 - total }
      }
    }
  }

  // Shifts and scales every group of positions to mean zero and spread one.
  private func standardized(
    _ parameters: [GraphNode], epsilon: Float, groupAxes: @escaping (Int) -> [Int],
    scaledAxes: @escaping (Int) -> [Int]
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step(parameters) { inputs in
      let x = inputs[0]
      let rank = x.shape.count
      let flipped = groupAxes(rank).map { rank - 1 - $0 }
      var result = x
      for group in groups(of: x.shape.reversed(), along: flipped) {
        let count = Double(Swift.max(group.count, 1))
        let mean = group.reduce(0) { $0 + x.values[$1] } / count
        let variance = group.reduce(0) { $0 + (x.values[$1] - mean) * (x.values[$1] - mean) } / count
        let spread = (variance + Double(epsilon)).squareRoot()
        for place in group { result.values[place] = (x.values[place] - mean) / spread }
      }
      guard inputs.count > 2 else { return result }
      return scaled(result, weight: inputs[1], bias: inputs[2], axes: scaledAxes(rank))
    }
  }

  private func nodes(
    _ first: some BNNSGraph.Builder.OperationParameter<T>, _ second: some BNNSGraph.Builder.OperationParameter<T>
  ) -> [GraphNode] {
    return [first.graphBuilderTensor(builder).node, second.graphBuilderTensor(builder).node]
  }

  public func batchNorm(
    mean: some BNNSGraph.Builder.OperationParameter<T>, variance: some BNNSGraph.Builder.OperationParameter<T>,
    weight: some BNNSGraph.Builder.OperationParameter<T>, bias: some BNNSGraph.Builder.OperationParameter<T>,
    epsilon: Float = .ulpOfOne.squareRoot()
  ) -> BNNSGraph.Builder.Tensor<T> {
    return batched(nodes(mean, variance) + nodes(weight, bias), epsilon)
  }

  public func batchNorm(
    mean: some BNNSGraph.Builder.OperationParameter<T>, variance: some BNNSGraph.Builder.OperationParameter<T>,
    epsilon: Float = .ulpOfOne.squareRoot()
  ) -> BNNSGraph.Builder.Tensor<T> {
    return batched(nodes(mean, variance), epsilon)
  }

  private func batched(_ parameters: [GraphNode], _ epsilon: Float) -> BNNSGraph.Builder.Tensor<T> {
    return step(parameters) { inputs in
      let x = inputs[0]
      let axis = x.shape.count > 1 ? 1 : 0
      let mean = lined(inputs[1], on: x.shape, axes: [axis])
      let variance = lined(inputs[2], on: x.shape, axes: [axis])
      var result = x
      for index in result.values.indices {
        result.values[index] = (x.values[index] - mean[index]) / (variance[index] + Double(epsilon)).squareRoot()
      }
      guard inputs.count > 4 else { return result }
      return scaled(result, weight: inputs[3], bias: inputs[4], axes: [axis])
    }
  }

  public func channelNorm(
    weight: some BNNSGraph.Builder.OperationParameter<T>, bias: some BNNSGraph.Builder.OperationParameter<T>,
    epsilon: Float = .ulpOfOne.squareRoot()
  ) -> BNNSGraph.Builder.Tensor<T> {
    return standardized(
      nodes(weight, bias), epsilon: epsilon, groupAxes: { $0 > 1 ? [1] : [0] }, scaledAxes: { $0 > 1 ? [1] : [0] })
  }

  public func channelNorm(epsilon: Float = .ulpOfOne.squareRoot()) -> BNNSGraph.Builder.Tensor<T> {
    return standardized([], epsilon: epsilon, groupAxes: { $0 > 1 ? [1] : [0] }, scaledAxes: { _ in [] })
  }

  public func instanceNorm(
    weight: some BNNSGraph.Builder.OperationParameter<T>, bias: some BNNSGraph.Builder.OperationParameter<T>,
    epsilon: Float = .ulpOfOne.squareRoot()
  ) -> BNNSGraph.Builder.Tensor<T> {
    return standardized(
      nodes(weight, bias), epsilon: epsilon, groupAxes: { Array(Swift.min(2, $0) ..< $0) },
      scaledAxes: { $0 > 1 ? [1] : [0] })
  }

  public func instanceNorm(epsilon: Float = .ulpOfOne.squareRoot()) -> BNNSGraph.Builder.Tensor<T> {
    return standardized(
      [], epsilon: epsilon, groupAxes: { Array(Swift.min(2, $0) ..< $0) }, scaledAxes: { _ in [] })
  }

  public func layerNorm(
    weight: some BNNSGraph.Builder.OperationParameter<T>, bias: some BNNSGraph.Builder.OperationParameter<T>,
    axes: [Int], epsilon: Float = .ulpOfOne.squareRoot()
  ) -> BNNSGraph.Builder.Tensor<T> {
    let real = { (rank: Int) in axes.map { $0 < 0 ? $0 + rank : $0 } }
    return standardized(nodes(weight, bias), epsilon: epsilon, groupAxes: real, scaledAxes: real)
  }

  public func layerNorm(axes: [Int], epsilon: Float = .ulpOfOne.squareRoot()) -> BNNSGraph.Builder.Tensor<T> {
    let real = { (rank: Int) in axes.map { $0 < 0 ? $0 + rank : $0 } }
    return standardized([], epsilon: epsilon, groupAxes: real, scaledAxes: { _ in [] })
  }

  // Divides each line along the channels by its length.
  public func l2Norm(epsilon: Float = .ulpOfOne.squareRoot()) -> BNNSGraph.Builder.Tensor<T> {
    return apply { value in
      alongAxis(value, value.shape.count > 1 ? 1 : 0) { line in
        let length = (line.reduce(0) { $0 + $1 * $1 } + Double(epsilon)).squareRoot()
        return line.map { $0 / length }
      }
    }
  }

  // Divides each line along the last dimension by its root mean square.
  public func rmsNorm(
    scale: some BNNSGraph.Builder.OperationParameter<T>, epsilon: Float = .ulpOfOne.squareRoot()
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step([scale.graphBuilderTensor(builder).node]) { inputs in
      let x = inputs[0]
      var result = alongAxis(x, -1) { line in
        let mean = line.reduce(0) { $0 + $1 * $1 } / Double(Swift.max(line.count, 1))
        return line.map { $0 / (mean + Double(epsilon)).squareRoot() }
      }
      let factors = lined(inputs[1], on: x.shape, axes: [x.shape.count - 1])
      for index in result.values.indices { result.values[index] *= factors[index] }
      return result
    }
  }
}

// A parameter that holds one value per step of the named axes, repeated over the others.
private func lined(_ parameter: GraphValue, on shape: [Int], axes: [Int]) -> [Double] {
  let sizes = axes.map { shape[$0] }
  let count = shape.reduce(1, *)
  if parameter.count != sizes.reduce(1, *) { return spread(parameter, to: shape) }
  return (0 ..< count).map { index in
    let place = rowPlace(index, shape)
    return parameter.values[rowOffset(axes.map { place[$0] }, sizes)]
  }
}

private func scaled(_ value: GraphValue, weight: GraphValue, bias: GraphValue, axes: [Int]) -> GraphValue {
  let factors = lined(weight, on: value.shape, axes: axes)
  let shifts = lined(bias, on: value.shape, axes: axes)
  var result = value
  for index in result.values.indices { result.values[index] = value.values[index] * factors[index] + shifts[index] }
  return result
}
