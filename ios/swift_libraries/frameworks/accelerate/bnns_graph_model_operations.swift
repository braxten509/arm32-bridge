// Turns the lines of a compiled model program into graph steps.
//
// Used by the model file reader.
// Uses the same graph steps that games build in Swift.
//
// Main parts, in order: names and constants, adding a line, math, layers, shaping.

private typealias Node = BNNSGraph.Builder.Tensor<Float>

struct ModelSteps {
  private let file: ModelFile
  private let builder = BNNSGraph.Builder()
  private var named: [String: GraphNode] = [:]
  private var constants: [String: ModelLiteral] = [:]
  private var inputs: [GraphNode] = []

  init(file: ModelFile) {
    self.file = file
  }

  mutating func argument(_ name: String, _ type: ModelType) {
    let node = GraphNode(
      .argument(shares: false), type: modelDataType(type.element), name: name, shape: type.shape
    ) { _ in throw BNNSGraph.Error.unableToExecute }
    named[name] = node
    inputs.append(node)
  }

  func graph(name: String, outputs: [String]) throws -> CompiledGraph {
    let found = try outputs.map { output -> GraphNode in
      guard let node = named[output] else { throw BNNSGraph.Error.unableToCreateGraph }
      node.name = output
      return node
    }
    return CompiledGraph(name: name, inputs: inputs, outputs: found)
  }

  // The values of an argument that must be known when compiling.
  private func fixed(_ line: ModelOperation, _ argument: String) -> [Double]? {
    guard let name = line.arguments[argument]?.first, let node = named[name], case .constant = node.role
    else { return nil }
    return (try? node.compute([]))?.values
  }

  private func whole(_ line: ModelOperation, _ argument: String, _ missing: [Int] = []) -> [Int] {
    return fixed(line, argument).map { $0.map { Int($0) } } ?? missing
  }

  private func scalar(_ line: ModelOperation, _ argument: String, _ missing: Double) -> Double {
    return fixed(line, argument)?.first ?? missing
  }

  private func flag(_ line: ModelOperation, _ argument: String, _ missing: Bool = false) -> Bool {
    return fixed(line, argument)?.first.map { $0 != 0 } ?? missing
  }

  // Text constants such as padding kinds are remembered by name.
  private func word(_ line: ModelOperation, _ argument: String) -> String {
    guard let name = line.arguments[argument]?.first, case .text(let text)? = constants[name] else { return "" }
    return text
  }

  mutating func add(_ line: ModelOperation) throws {
    if line.operation == "const" {
      try addConstant(line)
      return
    }
    let results = try made(line)
    guard results.count >= line.results.count else { throw BNNSGraph.Error.unableToCreateGraph }
    for (result, node) in zip(line.results, results) {
      // The declared type and shape are what the next steps see.
      named[result.name] = GraphNode(
        .operation, type: modelDataType(result.type.element), inputs: [node], shape: result.type.shape
      ) { $0[0] }
    }
  }

  private mutating func addConstant(_ line: ModelOperation) throws {
    guard let result = line.results.first, let literal = line.attributes["val"] else {
      throw BNNSGraph.Error.unableToCreateGraph
    }
    constants[result.name] = literal
    var values = literal.numbers
    if case .blob(let path, let offset) = literal {
      values = try file.stored(path, offset: offset, type: result.type)
    }
    if case .text = literal { return }
    let value = GraphValue(result.type.shape, values)
    named[result.name] = GraphNode(
      .constant, type: modelDataType(result.type.element), shape: result.type.shape
    ) { _ in value }
  }

  private func tensor(_ line: ModelOperation, _ argument: String) throws -> Node {
    guard let name = line.arguments[argument]?.first, let node = named[name] else {
      throw BNNSGraph.Error.unableToMakeGraph("\(line.operation) is missing \(argument).")
    }
    return Node(node, builder)
  }

  private func optional(_ line: ModelOperation, _ argument: String) -> Node? {
    return try? tensor(line, argument)
  }

  private func list(_ line: ModelOperation, _ argument: String) throws -> [Node] {
    return try (line.arguments[argument] ?? []).map { name in
      guard let node = named[name] else { throw BNNSGraph.Error.unableToCreateGraph }
      return Node(node, builder)
    }
  }

  private func padding(_ line: ModelOperation) -> BNNSGraph.Builder.ConvolutionPadding {
    switch word(line, "pad_type") {
    case "same", "same_upper": return .same
    case "same_lower": return .lower
    case "custom": return .custom(padding: whole(line, "pad"))
    default: return .valid
    }
  }

  private func made(_ line: ModelOperation) throws -> [GraphNode] {
    if let result = try mathStep(line) { return [result.node] }
    if let result = try layerStep(line) { return [result.node] }
    return try shapingSteps(line).map { $0.node }
  }

  private func binary(_ name: String) -> ((Double, Double) -> Double)? {
    switch name {
    case "add": return (+)
    case "sub": return (-)
    case "mul": return (*)
    case "real_div": return (/)
    case "floor_div": return { ($0 / $1).rounded(.down) }
    case "mod", "floor_mod": return { $0 - ($0 / $1).rounded(.down) * $1 }
    case "maximum": return { max($0, $1) }
    case "minimum": return { min($0, $1) }
    case "equal": return { $0 == $1 ? 1 : 0 }
    case "not_equal": return { $0 != $1 ? 1 : 0 }
    case "less": return { $0 < $1 ? 1 : 0 }
    case "less_equal": return { $0 <= $1 ? 1 : 0 }
    case "greater": return { $0 > $1 ? 1 : 0 }
    case "greater_equal": return { $0 >= $1 ? 1 : 0 }
    case "logical_and": return { $0 != 0 && $1 != 0 ? 1 : 0 }
    case "logical_or": return { $0 != 0 || $1 != 0 ? 1 : 0 }
    case "logical_xor": return { ($0 != 0) != ($1 != 0) ? 1 : 0 }
    default: return nil
    }
  }

  private func mathStep(_ line: ModelOperation) throws -> Node? {
    if let function = binary(line.operation) {
      return try tensor(line, "x").pairs(tensor(line, "y").node, function)
    }
    let alpha = Float(scalar(line, "alpha", 1))
    let beta = Float(scalar(line, "beta", 0))
    let epsilon = Float(scalar(line, "epsilon", 1e-12))
    switch line.operation {
    case "pow": return try tensor(line, "x").pow(y: tensor(line, "y"))
    case "relu": return try tensor(line, "x").relu()
    case "relu6": return try tensor(line, "x").relu6()
    case "leaky_relu": return try tensor(line, "x").leakyReLU(alpha: Float(scalar(line, "alpha", 0.01)))
    case "sigmoid": return try tensor(line, "x").sigmoid()
    case "sigmoid_hard": return try tensor(line, "x").hardSigmoid(alpha: alpha, beta: beta)
    case "tanh": return try tensor(line, "x").tanh()
    case "scaled_tanh": return try tensor(line, "x").scaledTanh(alpha: alpha, beta: beta)
    case "softplus": return try tensor(line, "x").softplus(alpha: 1)
    case "softsign": return try tensor(line, "x").softsign()
    case "elu": return try tensor(line, "x").elu(alpha: alpha)
    case "silu": return try tensor(line, "x").silu()
    case "erf": return try tensor(line, "x").erf()
    case "gelu":
      let input = try tensor(line, "x")
      switch word(line, "mode") {
      case "TANH_APPROXIMATION": return input.geluTanhApproximation()
      case "SIGMOID_APPROXIMATION": return input.geluSigmoidApproximation()
      default: return input.gelu()
      }
    case "prelu": return try tensor(line, "x").prelu(alpha: (fixed(line, "alpha") ?? []).map { Float($0) })
    case "abs": return try tensor(line, "x").abs()
    case "ceil": return try tensor(line, "x").ceil()
    case "floor": return try tensor(line, "x").floor()
    case "round": return try tensor(line, "x").round()
    case "sqrt": return try tensor(line, "x").sqrt()
    case "square": return try tensor(line, "x").each { $0 * $0 }
    case "sign": return try tensor(line, "x").each { $0 > 0 ? 1 : ($0 < 0 ? -1 : 0) }
    case "exp": return try tensor(line, "x").exp()
    case "exp2": return try tensor(line, "x").exp2()
    case "log": return try tensor(line, "x").log(epsilon: epsilon)
    case "rsqrt": return try tensor(line, "x").rsqrt(epsilon: epsilon)
    case "inverse": return try tensor(line, "x").reciprocal(epsilon: epsilon)
    case "cos": return try tensor(line, "x").cos()
    case "sin": return try tensor(line, "x").sin()
    case "tan": return try tensor(line, "x").tan()
    case "acos": return try tensor(line, "x").acos()
    case "asin": return try tensor(line, "x").asin()
    case "atan": return try tensor(line, "x").atan()
    case "cosh": return try tensor(line, "x").cosh()
    case "sinh": return try tensor(line, "x").sinh()
    case "logical_not": return try tensor(line, "x").each { $0 == 0 ? 1 : 0 }
    case "identity", "stop_gradient", "cast":
      let input = try tensor(line, "x")
      let target = word(line, "dtype")
      if target.isEmpty || target.hasPrefix("fp") { return input }
      if target == "bool" { return input.each { $0 != 0 ? 1 : 0 } }
      return input.each { $0.rounded(.towardZero) }
    case "clip":
      let low = scalar(line, "alpha", -.infinity)
      let high = scalar(line, "beta", .infinity)
      return try tensor(line, "x").each { min(max($0, low), high) }
    case "threshold": return try tensor(line, "x").thresholdedReLU(alpha: alpha)
    case "select":
      let condition = try tensor(line, "cond")
      let first = try tensor(line, "a").node
      let second = try tensor(line, "b").node
      return condition.step([first, second]) { combine($0) { $0[0] != 0 ? $0[1] : $0[2] } }
    default: return nil
    }
  }

  private func reduction(_ name: String) -> BNNS.ReductionFunction? {
    switch name {
    case "reduce_sum": return .sum
    case "reduce_mean": return .mean
    case "reduce_max": return .max
    case "reduce_min": return .min
    case "reduce_prod": return .product
    case "reduce_sum_square": return .sumOfSquares
    case "reduce_l1_norm": return .sumOfAbsolutes
    case "reduce_l2_norm": return .l2Norm
    case "reduce_log_sum": return .sumOfLogs(epsilon: 0)
    case "reduce_log_sum_exp": return .logSumExp
    default: return nil
    }
  }

  private func layerStep(_ line: ModelOperation) throws -> Node? {
    if let function = reduction(line.operation) {
      let axes = whole(line, "axes")
      let keep = flag(line, "keep_dims")
      let value = function.value
      // The log sum is the log of the whole sum, not a sum of logs.
      if line.operation == "reduce_log_sum" {
        return try tensor(line, "x").logSum(axes: axes, keepDimensions: keep)
      }
      return try tensor(line, "x").apply { reduced($0, axes: axes, keepDimensions: keep, value) }
    }
    switch line.operation {
    case "softmax": return try tensor(line, "x").softmax(axis: whole(line, "axis", [-1])[0])
    case "log_softmax": return try tensor(line, "x").logSoftmax(axis: whole(line, "axis", [-1])[0])
    case "matmul":
      return try tensor(line, "x").matmul(
        transpose: flag(line, "transpose_x"), other: tensor(line, "y"), transposeOther: flag(line, "transpose_y"))
    case "linear":
      let input = try tensor(line, "x")
      if let bias = optional(line, "bias") { return try input.linear(weight: tensor(line, "weight"), bias: bias) }
      return try input.linear(weight: tensor(line, "weight"))
    case "conv":
      let input = try tensor(line, "x")
      let strides = whole(line, "strides", [1, 1])
      let dilations = whole(line, "dilations", [1, 1])
      let groups = whole(line, "groups", [1])[0]
      if let bias = optional(line, "bias") {
        return try input.conv(
          weight: tensor(line, "weight"), strides: strides, bias: bias, padding: padding(line),
          dilations: dilations, groupCount: groups)
      }
      return try input.conv(
        weight: tensor(line, "weight"), strides: strides, padding: padding(line), dilations: dilations,
        groupCount: groups)
    case "conv_transpose":
      let input = try tensor(line, "x")
      let strides = whole(line, "strides", [1, 1])
      let dilations = whole(line, "dilations", [1, 1])
      let groups = whole(line, "groups", [1])[0]
      let extra = fixed(line, "output_padding").map { $0.map { Int($0) } }
      if let bias = optional(line, "bias") {
        return try input.convTranspose(
          weight: tensor(line, "weight"), strides: strides, bias: bias, padding: padding(line),
          outputPaddingValues: extra, dilations: dilations, groupCount: groups)
      }
      return try input.convTranspose(
        weight: tensor(line, "weight"), strides: strides, padding: padding(line), outputPaddingValues: extra,
        dilations: dilations, groupCount: groups)
    case "max_pool", "avg_pool", "l2_pool":
      var function = BNNSGraph.Builder.PoolingFunction.max
      if line.operation == "l2_pool" { function = .l2Norm }
      if line.operation == "avg_pool" {
        function = .average(includePadding: !flag(line, "exclude_padding_from_average", true))
      }
      return try tensor(line, "x").pooling(
        function, kernelSize: whole(line, "kernel_sizes"), strides: whole(line, "strides"),
        padding: padding(line), ceilingMode: flag(line, "ceil_mode") ? .ceiling : .floor)
    case "batch_norm":
      let input = try tensor(line, "x")
      let epsilon = Float(scalar(line, "epsilon", 1e-5))
      if let gamma = optional(line, "gamma"), let beta = optional(line, "beta") {
        return try input.batchNorm(
          mean: tensor(line, "mean"), variance: tensor(line, "variance"), weight: gamma, bias: beta,
          epsilon: epsilon)
      }
      return try input.batchNorm(mean: tensor(line, "mean"), variance: tensor(line, "variance"), epsilon: epsilon)
    case "layer_norm":
      let input = try tensor(line, "x")
      let axes = whole(line, "axes", [-1])
      let epsilon = Float(scalar(line, "epsilon", 1e-5))
      if let gamma = optional(line, "gamma"), let beta = optional(line, "beta") {
        return input.layerNorm(weight: gamma, bias: beta, axes: axes, epsilon: epsilon)
      }
      return input.layerNorm(axes: axes, epsilon: epsilon)
    case "instance_norm":
      let input = try tensor(line, "x")
      let epsilon = Float(scalar(line, "epsilon", 1e-5))
      if let gamma = optional(line, "gamma"), let beta = optional(line, "beta") {
        return input.instanceNorm(weight: gamma, bias: beta, epsilon: epsilon)
      }
      return input.instanceNorm(epsilon: epsilon)
    case "l2_norm": return try tensor(line, "x").l2Norm(epsilon: Float(scalar(line, "epsilon", 1e-12)))
    case "cumsum": return try tensor(line, "x").cumulativeSum(axis: whole(line, "axis", [0])[0])
    case "reduce_argmax", "reduce_argmin":
      let axis = whole(line, "axis", [-1])[0]
      let keep = flag(line, "keep_dims")
      let function: BNNS.ReductionFunction = line.operation == "reduce_argmax" ? .maxIndex : .minIndex
      return try tensor(line, "x").apply { reduced($0, axes: [axis], keepDimensions: keep, function.value) }
    default: return nil
    }
  }

  private func shapingSteps(_ line: ModelOperation) throws -> [Node] {
    switch line.operation {
    case "transpose": return [try tensor(line, "x").transpose(axes: whole(line, "perm"))]
    case "reshape": return [try tensor(line, "x").reshape(to: whole(line, "shape"))]
    case "expand_dims":
      return [whole(line, "axes").sorted().reduce(try tensor(line, "x")) { $0.unsqueeze(axis: $1) }]
    case "squeeze":
      let axes = whole(line, "axes")
      return [try tensor(line, "x").apply { value in
        let gone = axes.isEmpty
          ? value.shape.indices.filter { value.shape[$0] == 1 } : axes.map { value.axis($0) }
        return GraphValue(value.shape.indices.filter { !gone.contains($0) }.map { value.shape[$0] }, value.values)
      }]
    case "concat", "stack":
      var parts = try list(line, "values")
      let axis = whole(line, "axis", [0])[0]
      if line.operation == "stack" { parts = parts.map { $0.unsqueeze(axis: axis) } }
      return [builder.concatenate(parts, axis: axis)]
    case "split": return try split(line)
    case "slice_by_index", "slice_by_size": return [try slice(line)]
    case "pad":
      let fill = Float(scalar(line, "constant_val", 0))
      var kind = BNNSGraph.Builder.Padding.constant(value: fill)
      if word(line, "mode") == "reflect" { kind = .reflection }
      if word(line, "mode") == "replicate" { kind = .replication }
      return [try tensor(line, "x").pad(kind, padding: whole(line, "pad"))]
    case "gather":
      let indices = try tensor(line, "indices")
      return [try tensor(line, "x").gather(
        indices: indices.cast(to: Int32.self), axis: whole(line, "axis", [0])[0],
        batchDimensionCount: whole(line, "batch_dims", [0])[0])]
    case "gather_along_axis":
      return [try tensor(line, "x").gatherAlongAxis(
        indices: tensor(line, "indices").cast(to: Int32.self), axis: whole(line, "axis", [0])[0])]
    case "gather_nd":
      let indices = try tensor(line, "indices").cast(to: Int32.self)
      return [try tensor(line, "x").gatherND(indices: indices, batchDimensionCount: 0)]
    case "tile":
      let counts = whole(line, "reps")
      return [try tensor(line, "x").apply { value in
        let shape = value.shape.indices.map { value.shape[$0] * ($0 < counts.count ? counts[$0] : 1) }
        return picked(value, shape: shape) { place in
          place.indices.map { place[$0] % value.shape[$0] }
        }
      }]
    case "fill":
      let shape = whole(line, "shape")
      let value = scalar(line, "value", 0)
      return [builder.stored(GraphValue(shape, [Double](repeating: value, count: shape.reduce(1, *))), name: nil)]
    case "shape":
      let shape = try tensor(line, "x").tensorShape()
      return [Node(shape.node, builder)]
    default:
      throw BNNSGraph.Error.unableToMakeGraph("The model uses the operation \(line.operation).")
    }
  }

  private func split(_ line: ModelOperation) throws -> [Node] {
    let input = try tensor(line, "x")
    let axis = whole(line, "axis", [0])[0]
    let count = line.results.count
    var sizes = whole(line, "split_sizes")
    if sizes.isEmpty { sizes = line.results.map { $0.type.shape[axis < 0 ? axis + $0.type.shape.count : axis] } }
    return (0 ..< count).map { number in
      let start = sizes.prefix(number).reduce(0, +)
      let length = sizes[number]
      return input.apply { value in
        let real = value.axis(axis)
        var shape = value.shape
        shape[real] = length
        return picked(value, shape: shape) { place in
          var from = place
          from[real] += start
          return from
        }
      }
    }
  }

  private func slice(_ line: ModelOperation) throws -> Node {
    let bySize = line.operation == "slice_by_size"
    let begin = whole(line, "begin")
    let end = whole(line, bySize ? "size" : "end")
    let steps = whole(line, "stride")
    let beginMask = fixed(line, "begin_mask") ?? []
    let endMask = fixed(line, "end_mask") ?? []
    let dropMask = fixed(line, "squeeze_mask") ?? []
    return try tensor(line, "x").apply { value in
      func set(_ mask: [Double], _ axis: Int) -> Bool { return axis < mask.count && mask[axis] != 0 }
      let axes = value.shape.indices.map { axis -> [Int] in
        let length = value.shape[axis]
        let step = axis < steps.count && steps[axis] != 0 ? steps[axis] : 1
        func wrapped(_ place: Int) -> Int { return place < 0 ? place + length : place }
        var start = axis < begin.count ? wrapped(begin[axis]) : 0
        if set(beginMask, axis) { start = step > 0 ? 0 : length - 1 }
        var stop = axis < end.count ? wrapped(end[axis]) : length
        if bySize && axis < end.count { stop = end[axis] < 0 ? length : start + end[axis] * step }
        if set(endMask, axis) { stop = step > 0 ? length : -1 }
        start = max(min(start, step > 0 ? length : length - 1), 0)
        stop = step > 0 ? min(stop, length) : max(stop, -1)
        return Array(Swift.stride(from: start, to: stop, by: step))
      }
      let kept = value.shape.indices.filter { !set(dropMask, $0) }
      var place = [Int](repeating: 0, count: value.shape.count)
      return GraphValue(shape: kept.map { axes[$0].count }) { at in
        var next = 0
        for axis in value.shape.indices {
          if set(dropMask, axis) {
            place[axis] = axes[axis].first ?? 0
          } else {
            place[axis] = axes[axis][at[next]]
            next += 1
          }
        }
        return value[place]
      }
    }
  }
}
