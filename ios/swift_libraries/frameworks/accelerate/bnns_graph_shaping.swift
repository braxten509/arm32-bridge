// Graph steps that move values around: reshaping, joining, padding, gathering, scattering and sorting.
//
// Used by games that build graphs.
// Uses the graph values.
//
// Main parts, in order: shapes, joining and padding, gathering, scattering, ordering.

extension BNNSGraph.Builder.Tensor {
  public func unsqueeze(axis: Int) -> BNNSGraph.Builder.Tensor<T> {
    return apply { value in
      var shape = value.shape
      shape.insert(1, at: axis < 0 ? axis + shape.count + 1 : axis)
      return GraphValue(shape, value.values)
    }
  }

  public func squeeze(axis: Int) -> BNNSGraph.Builder.Tensor<T> {
    return apply { value in
      var shape = value.shape
      let real = value.axis(axis)
      guard shape.indices.contains(real), shape[real] == 1 else { throw BNNSGraph.Error.unableToExecute }
      shape.remove(at: real)
      return GraphValue(shape, value.values)
    }
  }

  // One length may be minus one, taking whatever the others leave.
  private static func reshaped(_ value: GraphValue, _ wanted: [Int]) throws -> GraphValue {
    var shape = wanted
    let known = wanted.filter { $0 >= 0 }.reduce(1, *)
    if let open = shape.firstIndex(of: -1) { shape[open] = value.count / Swift.max(known, 1) }
    guard shape.reduce(1, *) == value.count else { throw BNNSGraph.Error.unableToExecute }
    return GraphValue(shape, value.values)
  }

  public func reshape(to shape: some BNNSGraph.Builder.OperationParameter<Int32>) -> BNNSGraph.Builder.Tensor<T> {
    return step([shape.graphBuilderTensor(builder).node]) { inputs in
      try Self.reshaped(inputs[0], inputs[1].values.map { Int($0) })
    }
  }

  public func reshape(to shape: [Int]) -> BNNSGraph.Builder.Tensor<T> {
    return apply { try Self.reshaped($0, shape) }
  }

  public func tensorShape() -> BNNSGraph.Builder.Tensor<Int32> {
    return step([]) { inputs in
      GraphValue([inputs[0].shape.count], inputs[0].shape.map { Double($0) })
    }
  }

  public func transpose(axes: [Int]) -> BNNSGraph.Builder.Tensor<T> {
    return apply { value in
      let order = axes.map { value.axis($0) }
      guard order.sorted() == Array(value.shape.indices) else { throw BNNSGraph.Error.unableToExecute }
      return picked(value, shape: order.map { value.shape[$0] }) { place in
        var from = place
        for (axis, source) in order.enumerated() { from[source] = place[axis] }
        return from
      }
    }
  }

  // Amounts come in before and after pairs, for the last dimensions.
  public func pad(_ type: BNNSGraph.Builder.Padding, padding: [Int]) -> BNNSGraph.Builder.Tensor<T> {
    return apply { value in
      let rank = value.shape.count
      let amounts = [Int](repeating: 0, count: Swift.max(2 * rank - padding.count, 0)) + padding
      var fill = 0.0
      if case .constant(let constant) = type { fill = Double(constant) }
      let shape = (0 ..< rank).map { value.shape[$0] + amounts[2 * $0] + amounts[2 * $0 + 1] }
      return picked(value, shape: shape, fill: fill) { place in
        var from: [Int] = []
        for axis in 0 ..< rank {
          var position = place[axis] - amounts[2 * axis]
          let length = value.shape[axis]
          if position < 0 || position >= length {
            switch type {
            case .constant: return nil
            case .replication: position = Swift.min(Swift.max(position, 0), length - 1)
            case .reflection:
              let period = Swift.max(2 * length - 2, 1)
              position = (position % period + period) % period
              if position >= length { position = period - position }
            }
          }
          from.append(position)
        }
        return from
      }
    }
  }

  public func gather(
    indices: some BNNSGraph.Builder.OperationParameter<Int32>, axis: Int, batchDimensionCount: Int
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step([indices.graphBuilderTensor(builder).node]) { inputs in
      let value = inputs[0]
      let picks = inputs[1]
      let real = value.axis(axis)
      let batch = batchDimensionCount
      let own = Array(picks.shape.dropFirst(batch))
      let shape = Array(value.shape[0 ..< real]) + own + Array(value.shape[(real + 1)...])
      return picked(value, shape: shape) { place in
        let index = Array(place[0 ..< batch]) + Array(place[real ..< real + own.count])
        let chosen = Int(picks[index])
        let length = value.shape[real]
        return Array(place[0 ..< real]) + [chosen < 0 ? chosen + length : chosen]
          + Array(place[(real + own.count)...])
      }
    }
  }

  public func gatherAlongAxis(
    indices: some BNNSGraph.Builder.OperationParameter<Int32>, axis: Int
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step([indices.graphBuilderTensor(builder).node]) { inputs in
      let value = inputs[0]
      let picks = inputs[1]
      let real = value.axis(axis)
      return picked(value, shape: picks.shape) { place in
        var from = place
        let chosen = Int(picks[place])
        from[real] = chosen < 0 ? chosen + value.shape[real] : chosen
        return from
      }
    }
  }

  public func gatherND(
    indices: some BNNSGraph.Builder.OperationParameter<Int32>, batchDimensionCount: Int
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step([indices.graphBuilderTensor(builder).node]) { inputs in
      let value = inputs[0]
      let picks = inputs[1]
      let batch = batchDimensionCount
      let width = picks.shape.last ?? 0
      let outer = Array(picks.shape.dropLast())
      let shape = outer + Array(value.shape.dropFirst(batch + width))
      return picked(value, shape: shape) { place in
        let row = Array(place[0 ..< outer.count])
        let chosen = (0 ..< width).map { Int(picks[row + [$0]]) }
        return Array(place[0 ..< batch]) + chosen + Array(place[outer.count...])
      }
    }
  }

  private static func merged(_ old: Double, _ new: Double, _ mode: BNNSGraph.Builder.ScatterMode) -> Double {
    switch mode {
    case .update: return new
    case .add: return old + new
    case .subtract: return old - new
    case .multiply: return old * new
    case .divide: return old / new
    case .maximum: return Swift.max(old, new)
    case .minimum: return Swift.min(old, new)
    }
  }

  // Writes each update at the position the chosen function names.
  private static func scattered(
    _ data: GraphValue, _ updates: GraphValue, _ mode: BNNSGraph.Builder.ScatterMode,
    _ target: ([Int]) -> [Int]
  ) throws -> GraphValue {
    var result = data
    for index in 0 ..< updates.count {
      let place = target(rowPlace(index, updates.shape))
      guard place.count == data.shape.count, zip(place, data.shape).allSatisfy({ $0.0 >= 0 && $0.0 < $0.1 })
      else { throw BNNSGraph.Error.unableToExecute }
      let at = rowOffset(place, data.shape)
      result.values[at] = merged(result.values[at], updates.values[index], mode)
    }
    return result
  }

  public func scatter(
    updates: BNNSGraph.Builder.Tensor<T>, indices: some BNNSGraph.Builder.OperationParameter<Int32>,
    mode: BNNSGraph.Builder.ScatterMode, axis: Int
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step([updates.node, indices.graphBuilderTensor(builder).node]) { inputs in
      let picks = inputs[2]
      let real = inputs[0].axis(axis)
      return try Self.scattered(inputs[0], inputs[1], mode) { place in
        var target = place
        let chosen = Int(picks.values[place[real]])
        target[real] = chosen < 0 ? chosen + inputs[0].shape[real] : chosen
        return target
      }
    }
  }

  public func scatterAlongAxis(
    updates: BNNSGraph.Builder.Tensor<T>, indices: some BNNSGraph.Builder.OperationParameter<Int32>,
    mode: BNNSGraph.Builder.ScatterMode, axis: Int
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step([updates.node, indices.graphBuilderTensor(builder).node]) { inputs in
      let picks = inputs[2]
      let real = inputs[0].axis(axis)
      return try Self.scattered(inputs[0], inputs[1], mode) { place in
        var target = place
        let chosen = Int(picks[place])
        target[real] = chosen < 0 ? chosen + inputs[0].shape[real] : chosen
        return target
      }
    }
  }

  public func scatterND(
    updates: BNNSGraph.Builder.Tensor<T>, indices: some BNNSGraph.Builder.OperationParameter<Int32>,
    mode: BNNSGraph.Builder.ScatterMode
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step([updates.node, indices.graphBuilderTensor(builder).node]) { inputs in
      let picks = inputs[2]
      let width = picks.shape.last ?? 0
      let outer = picks.shape.count - 1
      return try Self.scattered(inputs[0], inputs[1], mode) { place in
        let row = Array(place[0 ..< outer])
        return (0 ..< width).map { Int(picks[row + [$0]]) } + Array(place[outer...])
      }
    }
  }

  private func extreme(
    _ axis: Int, _ keepDimension: Bool, _ function: BNNS.ReductionFunction
  ) -> BNNSGraph.Builder.Tensor<Int32> {
    return step([]) { inputs in
      reduced(inputs[0], axes: [axis], keepDimensions: keepDimension) { function.value($0) }
    }
  }

  public func argMin(axis: Int, keepDimension: Bool) -> BNNSGraph.Builder.Tensor<Int32> {
    return extreme(axis, keepDimension, .minIndex)
  }

  public func argMax(axis: Int, keepDimension: Bool) -> BNNSGraph.Builder.Tensor<Int32> {
    return extreme(axis, keepDimension, .maxIndex)
  }

  private static func order(_ line: [Double], largestFirst: Bool) -> [Int] {
    return line.indices.sorted { first, second in
      if line[first] == line[second] { return first < second }
      return largestFirst ? line[first] > line[second] : line[first] < line[second]
    }
  }

  public func argSort(axis: Int, sortOrder: BNNSGraph.Builder.SortOrder) -> BNNSGraph.Builder.Tensor<Int32> {
    return step([]) { inputs in
      alongAxis(inputs[0], axis) { line in
        Self.order(line, largestFirst: sortOrder == .descending).map { Double($0) }
      }
    }
  }

  public func topK(
    _ k: Int, axis: Int, findLargest: Bool
  ) -> (values: BNNSGraph.Builder.Tensor<T>, indices: BNNSGraph.Builder.Tensor<Int32>) {
    func best(_ value: GraphValue, places: Bool) -> GraphValue {
      let sorted = alongAxis(value, axis) { line in
        let order = Self.order(line, largestFirst: findLargest)
        return places ? order.map { Double($0) } : order.map { line[$0] }
      }
      let real = value.axis(axis)
      var shape = value.shape
      shape[real] = Swift.min(k, shape[real])
      return picked(sorted, shape: shape) { $0 }
    }
    let values: BNNSGraph.Builder.Tensor<T> = step([]) { best($0[0], places: false) }
    let indices: BNNSGraph.Builder.Tensor<Int32> = step([]) { best($0[0], places: true) }
    return (values, indices)
  }

  public func cumulativeSum(axis: Int) -> BNNSGraph.Builder.Tensor<T> {
    return apply { value in
      alongAxis(value, axis) { line in
        var total = 0.0
        return line.map { number in
          total += number
          return total
        }
      }
    }
  }
}

extension BNNSGraph.Builder {
  public func concatenate<T: BNNSScalar>(
    _ tensors: [BNNSGraph.Builder.Tensor<T>], axis: Int
  ) -> BNNSGraph.Builder.Tensor<T> {
    precondition(!tensors.isEmpty, "There must be a tensor to join.")
    return tensors[0].step(tensors.dropFirst().map { $0.node }) { inputs in
      let real = inputs[0].axis(axis)
      var shape = inputs[0].shape
      shape[real] = inputs.reduce(0) { $0 + $1.shape[real] }
      return GraphValue(shape: shape) { place in
        var from = place
        for input in inputs {
          if from[real] < input.shape[real] { return input[from] }
          from[real] -= input.shape[real]
        }
        return 0
      }
    }
  }
}
