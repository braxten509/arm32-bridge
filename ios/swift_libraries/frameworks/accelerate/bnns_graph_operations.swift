// Graph steps that work value by value: math, activations, comparisons, choosing and reducing.
//
// Used by games that build graphs.
// Uses the graph values and the activation functions.
//
// Main parts, in order: making steps, operators, comparisons, math, activations, reductions, norms.

import Foundation

extension BNNSGraph.Builder.Tensor {
  // A step from tensors to a new tensor; its shape is found by running it on zeros.
  func step<R: BNNSScalar>(
    _ others: [GraphNode], _ compute: @escaping ([GraphValue]) throws -> GraphValue
  ) -> BNNSGraph.Builder.Tensor<R> {
    let inputs = [node] + others
    var shape: [Int]? = nil
    if inputs.allSatisfy({ input in input.shape.map { !$0.contains { $0 < 0 } } ?? false }) {
      let zeros = inputs.map { input -> GraphValue in
        if case .constant = input.role, let value = try? input.compute([]) { return value }
        return GraphValue(zeros: input.shape ?? [])
      }
      shape = (try? compute(zeros))?.shape
    }
    let made = GraphNode(.operation, type: R.bnnsDataType, inputs: inputs, shape: shape, compute: compute)
    return BNNSGraph.Builder.Tensor<R>(made, builder)
  }

  func apply(_ compute: @escaping (GraphValue) throws -> GraphValue) -> BNNSGraph.Builder.Tensor<T> {
    return step([]) { try compute($0[0]) }
  }

  func apply<U: BNNSScalar>(
    _ other: BNNSGraph.Builder.Tensor<U>, _ compute: @escaping (GraphValue, GraphValue) throws -> GraphValue
  ) -> BNNSGraph.Builder.Tensor<T> {
    return step([other.node]) { try compute($0[0], $0[1]) }
  }

  func each(_ function: @escaping (Double) -> Double) -> BNNSGraph.Builder.Tensor<T> {
    return apply { GraphValue($0.shape, $0.values.map(function)) }
  }

  func pairs<R: BNNSScalar>(
    _ other: GraphNode, _ function: @escaping (Double, Double) -> Double
  ) -> BNNSGraph.Builder.Tensor<R> {
    return step([other]) { combine($0) { function($0[0], $0[1]) } }
  }
}

extension BNNSGraph.Builder.OperationParameter {
  private static func operate(
    _ tensor: BNNSGraph.Builder.Tensor<Element>, _ parameter: Self, first: Bool,
    _ function: @escaping (Double, Double) -> Double
  ) -> BNNSGraph.Builder.Tensor<Element> {
    let other = parameter.graphBuilderTensor(tensor.builder).node
    return tensor.pairs(other) { first ? function($0, $1) : function($1, $0) }
  }

  @_disfavoredOverload
  public static func * (
    lhs: Self, rhs: BNNSGraph.Builder.Tensor<Self.Element>
  ) -> BNNSGraph.Builder.Tensor<Self.Element> {
    return operate(rhs, lhs, first: false, *)
  }

  public static func * (
    lhs: BNNSGraph.Builder.Tensor<Self.Element>, rhs: Self
  ) -> BNNSGraph.Builder.Tensor<Self.Element> {
    return operate(lhs, rhs, first: true, *)
  }

  @_disfavoredOverload
  public static func + (
    lhs: Self, rhs: BNNSGraph.Builder.Tensor<Self.Element>
  ) -> BNNSGraph.Builder.Tensor<Self.Element> {
    return operate(rhs, lhs, first: false, +)
  }

  public static func + (
    lhs: BNNSGraph.Builder.Tensor<Self.Element>, rhs: Self
  ) -> BNNSGraph.Builder.Tensor<Self.Element> {
    return operate(lhs, rhs, first: true, +)
  }

  @_disfavoredOverload
  public static func / (
    lhs: Self, rhs: BNNSGraph.Builder.Tensor<Self.Element>
  ) -> BNNSGraph.Builder.Tensor<Self.Element> {
    return operate(rhs, lhs, first: false, /)
  }

  public static func / (
    lhs: BNNSGraph.Builder.Tensor<Self.Element>, rhs: Self
  ) -> BNNSGraph.Builder.Tensor<Self.Element> {
    return operate(lhs, rhs, first: true, /)
  }

  @_disfavoredOverload
  public static func - (
    lhs: Self, rhs: BNNSGraph.Builder.Tensor<Self.Element>
  ) -> BNNSGraph.Builder.Tensor<Self.Element> {
    return operate(rhs, lhs, first: false, -)
  }

  public static func - (
    lhs: BNNSGraph.Builder.Tensor<Self.Element>, rhs: Self
  ) -> BNNSGraph.Builder.Tensor<Self.Element> {
    return operate(lhs, rhs, first: true, -)
  }

  public static func % (
    lhs: BNNSGraph.Builder.Tensor<Self.Element>, rhs: Self
  ) -> BNNSGraph.Builder.Tensor<Self.Element> {
    return operate(lhs, rhs, first: true) { $0.truncatingRemainder(dividingBy: $1) }
  }
}

extension BNNSGraph.Builder.Tensor where T: BNNSGraph.Builder.OperationParameter {
  public static func .== (
    lhs: BNNSGraph.Builder.Tensor<T>, rhs: BNNSGraph.Builder.Tensor<T>
  ) -> BNNSGraph.Builder.Tensor<Bool> {
    return lhs.pairs(rhs.node) { $0 == $1 ? 1 : 0 }
  }

  public static func .!= (
    lhs: BNNSGraph.Builder.Tensor<T>, rhs: BNNSGraph.Builder.Tensor<T>
  ) -> BNNSGraph.Builder.Tensor<Bool> {
    return lhs.pairs(rhs.node) { $0 != $1 ? 1 : 0 }
  }

  public static func .< (
    lhs: BNNSGraph.Builder.Tensor<T>, rhs: BNNSGraph.Builder.Tensor<T>
  ) -> BNNSGraph.Builder.Tensor<Bool> {
    return lhs.pairs(rhs.node) { $0 < $1 ? 1 : 0 }
  }

  public static func .<= (
    lhs: BNNSGraph.Builder.Tensor<T>, rhs: BNNSGraph.Builder.Tensor<T>
  ) -> BNNSGraph.Builder.Tensor<Bool> {
    return lhs.pairs(rhs.node) { $0 <= $1 ? 1 : 0 }
  }

  public static func .> (
    lhs: BNNSGraph.Builder.Tensor<T>, rhs: BNNSGraph.Builder.Tensor<T>
  ) -> BNNSGraph.Builder.Tensor<Bool> {
    return lhs.pairs(rhs.node) { $0 > $1 ? 1 : 0 }
  }

  public static func .>= (
    lhs: BNNSGraph.Builder.Tensor<T>, rhs: BNNSGraph.Builder.Tensor<T>
  ) -> BNNSGraph.Builder.Tensor<Bool> {
    return lhs.pairs(rhs.node) { $0 >= $1 ? 1 : 0 }
  }
}

extension BNNSGraph.Builder.Tensor where T == Bool {
  public static prefix func .! (rhs: BNNSGraph.Builder.Tensor<Bool>) -> BNNSGraph.Builder.Tensor<Bool> {
    return rhs.each { $0 == 0 ? 1 : 0 }
  }

  public static func .& (
    lhs: BNNSGraph.Builder.Tensor<Bool>, rhs: BNNSGraph.Builder.Tensor<Bool>
  ) -> BNNSGraph.Builder.Tensor<Bool> {
    return lhs.pairs(rhs.node) { $0 != 0 && $1 != 0 ? 1 : 0 }
  }

  public static func .| (
    lhs: BNNSGraph.Builder.Tensor<Bool>, rhs: BNNSGraph.Builder.Tensor<Bool>
  ) -> BNNSGraph.Builder.Tensor<Bool> {
    return lhs.pairs(rhs.node) { $0 != 0 || $1 != 0 ? 1 : 0 }
  }

  public static func .^ (
    lhs: BNNSGraph.Builder.Tensor<Bool>, rhs: BNNSGraph.Builder.Tensor<Bool>
  ) -> BNNSGraph.Builder.Tensor<Bool> {
    return lhs.pairs(rhs.node) { ($0 != 0) != ($1 != 0) ? 1 : 0 }
  }

  private func chosen<U: BNNSScalar>(_ first: GraphNode, _ second: GraphNode) -> BNNSGraph.Builder.Tensor<U> {
    return step([first, second]) { combine($0) { $0[0] != 0 ? $0[1] : $0[2] } }
  }

  public func select<U: BNNSScalar>(
    _ valueIfTrue: BNNSGraph.Builder.Tensor<U>, _ valueIfFalse: BNNSGraph.Builder.Tensor<U>
  ) -> BNNSGraph.Builder.Tensor<U> {
    return chosen(valueIfTrue.node, valueIfFalse.node)
  }

  public func select<U: BNNSScalar>(
    _ valueIfTrue: BNNSGraph.Builder.Tensor<U>, _ valueIfFalse: any BNNSGraph.Builder.OperationParameter<U>
  ) -> BNNSGraph.Builder.Tensor<U> {
    return chosen(valueIfTrue.node, valueIfFalse.graphBuilderTensor(builder).node)
  }

  public func select<U: BNNSScalar>(
    _ valueIfTrue: any BNNSGraph.Builder.OperationParameter<U>, _ valueIfFalse: BNNSGraph.Builder.Tensor<U>
  ) -> BNNSGraph.Builder.Tensor<U> {
    return chosen(valueIfTrue.graphBuilderTensor(builder).node, valueIfFalse.node)
  }
}

extension BNNSGraph.Builder.Tensor {
  private func activated(_ function: BNNS.ActivationFunction) -> BNNSGraph.Builder.Tensor<T> {
    return each { function.value($0) }
  }

  public func relu() -> BNNSGraph.Builder.Tensor<T> { return activated(.rectifiedLinear) }
  public func relu6() -> BNNSGraph.Builder.Tensor<T> { return each { Swift.min(Swift.max($0, 0), 6) } }
  public func sigmoid() -> BNNSGraph.Builder.Tensor<T> { return activated(.sigmoid) }
  public func softsign() -> BNNSGraph.Builder.Tensor<T> { return activated(.softsign) }
  public func silu() -> BNNSGraph.Builder.Tensor<T> { return activated(.silu) }
  public func erf() -> BNNSGraph.Builder.Tensor<T> { return each { Foundation.erf($0) } }
  public func gelu() -> BNNSGraph.Builder.Tensor<T> {
    return each { 0.5 * $0 * (1 + Foundation.erf($0 / 2.0.squareRoot())) }
  }
  public func geluTanhApproximation() -> BNNSGraph.Builder.Tensor<T> {
    return each { 0.5 * $0 * (1 + Foundation.tanh((2 / Double.pi).squareRoot() * ($0 + 0.044715 * $0 * $0 * $0))) }
  }
  public func geluSigmoidApproximation() -> BNNSGraph.Builder.Tensor<T> {
    return each { $0 / (1 + Swift._exp(-1.702 * $0)) }
  }
  public func hardSwish() -> BNNSGraph.Builder.Tensor<T> {
    return each { $0 * Swift.min(Swift.max($0 / 6 + 0.5, 0), 1) }
  }

  public func leakyReLU(alpha: Float = 0.01) -> BNNSGraph.Builder.Tensor<T> {
    return activated(.leakyRectifiedLinear(alpha: alpha))
  }

  public func clampedReLU(alpha: Float, beta: Float) -> BNNSGraph.Builder.Tensor<T> {
    return each { Swift.min(Swift.max($0, Double(alpha)), Double(beta)) }
  }

  public func scaledTanh(alpha: Float, beta: Float) -> BNNSGraph.Builder.Tensor<T> {
    return activated(.scaledTanh(alpha: alpha, beta: beta))
  }

  public func hardSigmoid(alpha: Float, beta: Float) -> BNNSGraph.Builder.Tensor<T> {
    return activated(.hardSigmoid(alpha: alpha, beta: beta))
  }

  public func softplus(alpha: Float) -> BNNSGraph.Builder.Tensor<T> {
    return each { x in
      let scale = Double(alpha)
      let grown = scale * x > 30 ? scale * x : Foundation.log1p(Swift._exp(scale * x))
      return grown / scale
    }
  }

  public func elu(alpha: Float) -> BNNSGraph.Builder.Tensor<T> { return activated(.elu(alpha: alpha)) }

  public func thresholdedReLU(alpha: Float) -> BNNSGraph.Builder.Tensor<T> {
    return each { $0 > Double(alpha) ? $0 : 0 }
  }

  // One slope for all values, or one for each channel along the second dimension.
  public func prelu(alpha: [Float]) -> BNNSGraph.Builder.Tensor<T> {
    return apply { value in
      let channels = value.shape.count > 1 ? value.shape[1] : 1
      let inner = value.shape.dropFirst(2).reduce(1, *)
      var result = value
      for (index, x) in value.values.enumerated() where x < 0 {
        let channel = alpha.count > 1 ? index / inner % channels : 0
        result.values[index] = x * Double(alpha[channel % Swift.max(alpha.count, 1)])
      }
      return result
    }
  }

  public func cos() -> BNNSGraph.Builder.Tensor<T> { return each { Swift._cos($0) } }
  public func cosh() -> BNNSGraph.Builder.Tensor<T> { return each { Foundation.cosh($0) } }
  public func sin() -> BNNSGraph.Builder.Tensor<T> { return each { Swift._sin($0) } }
  public func sinh() -> BNNSGraph.Builder.Tensor<T> { return each { Foundation.sinh($0) } }
  public func tan() -> BNNSGraph.Builder.Tensor<T> { return each { Foundation.tan($0) } }
  public func tanh() -> BNNSGraph.Builder.Tensor<T> { return each { Foundation.tanh($0) } }
  public func acos() -> BNNSGraph.Builder.Tensor<T> { return each { Foundation.acos($0) } }
  public func acosh() -> BNNSGraph.Builder.Tensor<T> { return each { Foundation.acosh($0) } }
  public func asin() -> BNNSGraph.Builder.Tensor<T> { return each { Foundation.asin($0) } }
  public func asinh() -> BNNSGraph.Builder.Tensor<T> { return each { Foundation.asinh($0) } }
  public func atan() -> BNNSGraph.Builder.Tensor<T> { return each { Foundation.atan($0) } }
  public func atanh() -> BNNSGraph.Builder.Tensor<T> { return each { Foundation.atanh($0) } }
  public func exp() -> BNNSGraph.Builder.Tensor<T> { return each { Swift._exp($0) } }
  public func exp2() -> BNNSGraph.Builder.Tensor<T> { return each { Swift._exp2($0) } }
  public func sqrt() -> BNNSGraph.Builder.Tensor<T> { return each { $0.squareRoot() } }
  public func abs() -> BNNSGraph.Builder.Tensor<T> { return each { Swift.abs($0) } }
  public func ceil() -> BNNSGraph.Builder.Tensor<T> { return each { $0.rounded(.up) } }
  public func floor() -> BNNSGraph.Builder.Tensor<T> { return each { $0.rounded(.down) } }
  public func round() -> BNNSGraph.Builder.Tensor<T> { return each { $0.rounded(.toNearestOrEven) } }

  public func log(epsilon: Float = .ulpOfOne.squareRoot()) -> BNNSGraph.Builder.Tensor<T> {
    return each { Swift._log($0 + Double(epsilon)) }
  }

  public func rsqrt(epsilon: Float = .ulpOfOne.squareRoot()) -> BNNSGraph.Builder.Tensor<T> {
    return each { 1 / ($0 + Double(epsilon)).squareRoot() }
  }

  public func reciprocal(epsilon: Float = .ulpOfOne.squareRoot()) -> BNNSGraph.Builder.Tensor<T> {
    return each { 1 / ($0 + Double(epsilon)) }
  }

  public func clip(to bounds: ClosedRange<Float>) -> BNNSGraph.Builder.Tensor<T> {
    return each { Swift.min(Swift.max($0, Double(bounds.lowerBound)), Double(bounds.upperBound)) }
  }

  public func threshold(to lowerBound: Float) -> BNNSGraph.Builder.Tensor<T> {
    return each { Swift.max($0, Double(lowerBound)) }
  }

  private func paired(
    _ parameter: some BNNSGraph.Builder.OperationParameter<T>, _ function: @escaping (Double, Double) -> Double
  ) -> BNNSGraph.Builder.Tensor<T> {
    return pairs(parameter.graphBuilderTensor(builder).node, function)
  }

  public func pow(y: some BNNSGraph.Builder.OperationParameter<T>) -> BNNSGraph.Builder.Tensor<T> {
    return paired(y) { Foundation.pow($0, $1) }
  }

  public func max(y: some BNNSGraph.Builder.OperationParameter<T>) -> BNNSGraph.Builder.Tensor<T> {
    return paired(y) { Swift.max($0, $1) }
  }

  public func min(y: some BNNSGraph.Builder.OperationParameter<T>) -> BNNSGraph.Builder.Tensor<T> {
    return paired(y) { Swift.min($0, $1) }
  }

  public func fma(
    y: some BNNSGraph.Builder.OperationParameter<T>, z: some BNNSGraph.Builder.OperationParameter<T>
  ) -> BNNSGraph.Builder.Tensor<T> {
    let others = [y.graphBuilderTensor(builder).node, z.graphBuilderTensor(builder).node]
    return step(others) { combine($0) { $0[0] * $0[1] + $0[2] } }
  }

  public func cast<U: BNNSScalar>(to type: U.Type) -> BNNSGraph.Builder.Tensor<U> {
    let target = dataTypeNumber(U.bnnsDataType)
    return step([]) { inputs in
      let value = inputs[0]
      if target == 0x100008 { return GraphValue(value.shape, value.values.map { $0 != 0 ? 1 : 0 }) }
      // Whole number types cut off the fraction.
      if target & 0x10000 == 0 { return GraphValue(value.shape, value.values.map { $0.rounded(.towardZero) }) }
      return value
    }
  }

  private func reducing(
    _ axes: [Int], _ keepDimensions: Bool, _ function: @escaping ([Double]) -> Double
  ) -> BNNSGraph.Builder.Tensor<T> {
    return apply { reduced($0, axes: axes, keepDimensions: keepDimensions, function) }
  }

  public func sum(axes: [Int], keepDimensions: Bool) -> BNNSGraph.Builder.Tensor<T> {
    return reducing(axes, keepDimensions) { BNNS.ReductionFunction.sum.value($0) }
  }

  public func sumOfSquares(axes: [Int], keepDimensions: Bool) -> BNNSGraph.Builder.Tensor<T> {
    return reducing(axes, keepDimensions) { BNNS.ReductionFunction.sumOfSquares.value($0) }
  }

  public func product(axes: [Int], keepDimensions: Bool) -> BNNSGraph.Builder.Tensor<T> {
    return reducing(axes, keepDimensions) { BNNS.ReductionFunction.product.value($0) }
  }

  public func mean(axes: [Int], keepDimensions: Bool) -> BNNSGraph.Builder.Tensor<T> {
    return reducing(axes, keepDimensions) { BNNS.ReductionFunction.mean.value($0) }
  }

  public func minimum(axes: [Int], keepDimensions: Bool) -> BNNSGraph.Builder.Tensor<T> {
    return reducing(axes, keepDimensions) { BNNS.ReductionFunction.min.value($0) }
  }

  public func maximum(axes: [Int], keepDimensions: Bool) -> BNNSGraph.Builder.Tensor<T> {
    return reducing(axes, keepDimensions) { BNNS.ReductionFunction.max.value($0) }
  }

  public func l1Norm(axes: [Int], keepDimensions: Bool) -> BNNSGraph.Builder.Tensor<T> {
    return reducing(axes, keepDimensions) { BNNS.ReductionFunction.sumOfAbsolutes.value($0) }
  }

  public func l2Norm(axes: [Int], keepDimensions: Bool) -> BNNSGraph.Builder.Tensor<T> {
    return reducing(axes, keepDimensions) { BNNS.ReductionFunction.l2Norm.value($0) }
  }

  public func logSum(axes: [Int], keepDimensions: Bool) -> BNNSGraph.Builder.Tensor<T> {
    return reducing(axes, keepDimensions) { Swift._log($0.reduce(0, +)) }
  }

  public func logSumExp(axes: [Int], keepDimensions: Bool) -> BNNSGraph.Builder.Tensor<T> {
    return reducing(axes, keepDimensions) { BNNS.ReductionFunction.logSumExp.value($0) }
  }
}
