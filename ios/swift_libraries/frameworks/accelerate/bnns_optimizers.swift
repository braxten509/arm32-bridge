// The update rules of neural network training: Adam, AdamW, momentum descent and RMSProp.
//
// Used by games that train small neural networks on the device.
// Uses the array descriptors.
//
// Main parts, in order: the protocol, clipping, the shared walk, Adam, AdamW, descent, RMSProp.

import Foundation

public protocol BNNSOptimizer {
  func step(
    parameters: [BNNSNDArrayDescriptor], gradients: [BNNSNDArrayDescriptor],
    accumulators: [BNNSNDArrayDescriptor], filterParameters: BNNSFilterParameters?) throws
  var bnnsOptimizerFunction: BNNSOptimizerFunction { get }
  var accumulatorCountMultiplier: Int { get }
}

extension BNNSOptimizer {
  public func step(
    parameters: [BNNSNDArrayDescriptor], gradients: [BNNSNDArrayDescriptor],
    accumulators: [BNNSNDArrayDescriptor], filterParameters: BNNSFilterParameters? = nil
  ) throws {
    try step(
      parameters: parameters, gradients: gradients, accumulators: accumulators,
      filterParameters: filterParameters)
  }
}

extension BNNS {
  public enum GradientClipping {
    case none
    case byValue(bounds: ClosedRange<Float>)
    case byNorm(threshold: Float)
    case byGlobalNorm(threshold: Float, globalNorm: Float = 0)

    init(_ bounds: ClosedRange<Float>?) {
      self = bounds.map { GradientClipping.byValue(bounds: $0) } ?? GradientClipping.none
    }

    var bounds: ClosedRange<Float>? {
      if case .byValue(let bounds) = self { return bounds }
      return Optional.none
    }

    fileprivate func apply(_ gradients: inout [[Double]]) {
      func length(_ values: [Double]) -> Double {
        return values.reduce(0) { $0 + $1 * $1 }.squareRoot()
      }
      switch self {
      case .none: break
      case .byValue(let bounds):
        let low = Double(bounds.lowerBound)
        let high = Double(bounds.upperBound)
        gradients = gradients.map { $0.map { min(max($0, low), high) } }
      case .byNorm(let threshold):
        gradients = gradients.map { values in
          let size = length(values)
          return size > Double(threshold) ? values.map { $0 * Double(threshold) / size } : values
        }
      case .byGlobalNorm(let threshold, let globalNorm):
        let size = globalNorm > 0 ? Double(globalNorm) : length(gradients.flatMap { $0 })
        guard size > Double(threshold) else { break }
        gradients = gradients.map { $0.map { $0 * Double(threshold) / size } }
      }
    }
  }

  // Runs one update rule over every value of every parameter array.
  fileprivate static func optimize(
    _ parameters: [BNNSNDArrayDescriptor], _ gradients: [BNNSNDArrayDescriptor],
    _ accumulators: [BNNSNDArrayDescriptor], multiplier: Int, clipping: GradientClipping, scale: Float,
    update: (_ value: inout Double, _ gradient: Double, _ kept: inout [Double]) -> Void
  ) throws {
    guard parameters.count == gradients.count, accumulators.count == parameters.count * multiplier else {
      throw BNNS.Error.optimizerStepFail
    }
    var changes = gradients.map { descriptor in descriptor.values().map { $0 * Double(scale) } }
    clipping.apply(&changes)
    for (number, parameter) in parameters.enumerated() {
      var values = parameter.values()
      let stores = (0 ..< multiplier).map { accumulators[number * multiplier + $0] }
      var kept = stores.map { $0.values() }
      guard changes[number].count == values.count, kept.allSatisfy({ $0.count == values.count }) else {
        throw BNNS.Error.optimizerStepFail
      }
      for index in values.indices {
        var own = kept.map { $0[index] }
        update(&values[index], changes[number][index], &own)
        for slot in 0 ..< multiplier { kept[slot][index] = own[slot] }
      }
      parameter.setValues(values)
      for slot in 0 ..< multiplier { stores[slot].setValues(kept[slot]) }
    }
  }

  // The gradient with the pull of the chosen penalty added: one for sizes, two for squares.
  fileprivate static func penalized(
    _ gradient: Double, _ value: Double, _ function: BNNSOptimizerRegularizationFunction, _ scale: Float
  ) -> Double {
    let number = withUnsafeBytes(of: function) { $0.load(as: UInt32.self) }
    if number == 1 { return gradient + Double(scale) * (value > 0 ? 1 : (value < 0 ? -1 : 0)) }
    if number == 2 { return gradient + Double(scale) * value }
    return gradient
  }

  fileprivate struct AdamSettings {
    var learningRate: Float
    var beta1: Float
    var beta2: Float
    var timeStep: Float
    var epsilon: Float
    var keepsLargest: Bool

    func update(_ value: inout Double, _ gradient: Double, _ kept: inout [Double]) {
      let first = Double(beta1)
      let second = Double(beta2)
      let step = Double(max(timeStep, 1))
      kept[0] = first * kept[0] + (1 - first) * gradient
      kept[1] = second * kept[1] + (1 - second) * gradient * gradient
      var spread = kept[1]
      if keepsLargest {
        kept[2] = max(kept[2], spread)
        spread = kept[2]
      }
      let rate = Double(learningRate) * (1 - pow(second, step)).squareRoot() / (1 - pow(first, step))
      value -= rate * kept[0] / (spread.squareRoot() + Double(epsilon))
    }
  }

  public struct AdamOptimizer: BNNSOptimizer {
    public var learningRate: Float
    public var beta1: Float
    public var beta2: Float
    public var timeStep: Float
    public var epsilon: Float
    public var gradientScale: Float
    public var regularizationScale: Float
    public var regularizationFunction: BNNSOptimizerRegularizationFunction
    private var clipping: BNNS.GradientClipping
    private var largest: Bool

    public init(
      learningRate: Float, beta1: Float, beta2: Float, timeStep: Float, epsilon: Float, gradientScale: Float,
      regularizationScale: Float, clipsGradientsTo gradientBounds: ClosedRange<Float>? = nil,
      regularizationFunction: BNNSOptimizerRegularizationFunction
    ) {
      self.learningRate = learningRate
      self.beta1 = beta1
      self.beta2 = beta2
      self.timeStep = timeStep
      self.epsilon = epsilon
      self.gradientScale = gradientScale
      self.regularizationScale = regularizationScale
      self.regularizationFunction = regularizationFunction
      clipping = GradientClipping(gradientBounds)
      largest = false
    }

    public var gradientBounds: ClosedRange<Float>? {
      get { return clipping.bounds }
      set { clipping = GradientClipping(newValue) }
    }

    public var accumulatorCountMultiplier: Int { return largest ? 3 : 2 }

    public var bnnsOptimizerFunction: BNNSOptimizerFunction {
      return foreignValue(largest ? 4 : 2, as: BNNSOptimizerFunction.self)
    }

    public func step(
      parameters: [BNNSNDArrayDescriptor], gradients: [BNNSNDArrayDescriptor],
      accumulators: [BNNSNDArrayDescriptor], filterParameters: BNNSFilterParameters?
    ) throws {
      let settings = AdamSettings(
        learningRate: learningRate, beta1: beta1, beta2: beta2, timeStep: timeStep, epsilon: epsilon,
        keepsLargest: largest)
      let function = regularizationFunction
      let penalty = regularizationScale
      try BNNS.optimize(
        parameters, gradients, accumulators, multiplier: accumulatorCountMultiplier, clipping: clipping,
        scale: gradientScale
      ) { value, gradient, kept in
        settings.update(&value, BNNS.penalized(gradient, value, function, penalty), &kept)
      }
    }
  }

  public struct AdamWOptimizer: BNNSOptimizer {
    public var learningRate: Float
    public var beta1: Float
    public var beta2: Float
    public var timeStep: Float
    public var epsilon: Float
    public var gradientScale: Float
    public var weightDecay: Float
    public var gradientClipping: BNNS.GradientClipping
    private var largest: Bool

    public init(
      learningRate: Float = 0.001, beta1: Float = 0.9, beta2: Float = 0.999, timeStep: Float = 1,
      epsilon: Float = 1e-8, gradientScale: Float, weightDecay: Float = 1e-2,
      gradientClipping: BNNS.GradientClipping, usesAMSGrad: Bool = false
    ) {
      self.learningRate = learningRate
      self.beta1 = beta1
      self.beta2 = beta2
      self.timeStep = timeStep
      self.epsilon = epsilon
      self.gradientScale = gradientScale
      self.weightDecay = weightDecay
      self.gradientClipping = gradientClipping
      largest = usesAMSGrad
    }

    public var accumulatorCountMultiplier: Int { return largest ? 3 : 2 }

    public var bnnsOptimizerFunction: BNNSOptimizerFunction {
      return foreignValue(largest ? 6 : 5, as: BNNSOptimizerFunction.self)
    }

    public func step(
      parameters: [BNNSNDArrayDescriptor], gradients: [BNNSNDArrayDescriptor],
      accumulators: [BNNSNDArrayDescriptor], filterParameters: BNNSFilterParameters?
    ) throws {
      let settings = AdamSettings(
        learningRate: learningRate, beta1: beta1, beta2: beta2, timeStep: timeStep, epsilon: epsilon,
        keepsLargest: largest)
      let decay = Double(learningRate * weightDecay)
      try BNNS.optimize(
        parameters, gradients, accumulators, multiplier: accumulatorCountMultiplier, clipping: gradientClipping,
        scale: gradientScale
      ) { value, gradient, kept in
        value -= decay * value
        settings.update(&value, gradient, &kept)
      }
    }
  }

  public struct SGDMomentumOptimizer: BNNSOptimizer {
    public var learningRate: Float
    public var momentum: Float
    public var gradientScale: Float
    public var regularizationScale: Float
    public var usesNesterovMomentum: Bool
    public var regularizationFunction: BNNSOptimizerRegularizationFunction
    public var sgdMomentumVariant: BNNSOptimizerSGDMomentumVariant
    private var clipping: BNNS.GradientClipping

    public init(
      learningRate: Float, momentum: Float, gradientScale: Float, regularizationScale: Float,
      clipsGradientsTo gradientBounds: ClosedRange<Float>? = nil, usesNestrovMomentum: Bool,
      regularizationFunction: BNNSOptimizerRegularizationFunction,
      sgdMomentumVariant: BNNSOptimizerSGDMomentumVariant
    ) {
      self.init(
        learningRate: learningRate, momentum: momentum, gradientScale: gradientScale,
        regularizationScale: regularizationScale, gradientClipping: GradientClipping(gradientBounds),
        usesNesterovMomentum: usesNestrovMomentum, regularizationFunction: regularizationFunction,
        sgdMomentumVariant: sgdMomentumVariant)
    }

    public init(
      learningRate: Float, momentum: Float, gradientScale: Float, regularizationScale: Float,
      clipsGradientsTo gradientBounds: ClosedRange<Float>? = nil, usesNesterovMomentum: Bool,
      regularizationFunction: BNNSOptimizerRegularizationFunction,
      sgdMomentumVariant: BNNSOptimizerSGDMomentumVariant
    ) {
      self.init(
        learningRate: learningRate, momentum: momentum, gradientScale: gradientScale,
        regularizationScale: regularizationScale, gradientClipping: GradientClipping(gradientBounds),
        usesNesterovMomentum: usesNesterovMomentum, regularizationFunction: regularizationFunction,
        sgdMomentumVariant: sgdMomentumVariant)
    }

    public init(
      learningRate: Float, momentum: Float = 0, gradientScale: Float, regularizationScale: Float,
      gradientClipping: BNNS.GradientClipping, usesNesterovMomentum: Bool = false,
      regularizationFunction: BNNSOptimizerRegularizationFunction,
      sgdMomentumVariant: BNNSOptimizerSGDMomentumVariant
    ) {
      self.learningRate = learningRate
      self.momentum = momentum
      self.gradientScale = gradientScale
      self.regularizationScale = regularizationScale
      self.usesNesterovMomentum = usesNesterovMomentum
      self.regularizationFunction = regularizationFunction
      self.sgdMomentumVariant = sgdMomentumVariant
      clipping = gradientClipping
    }

    public var usesNestrovMomentum: Bool {
      get { return usesNesterovMomentum }
      set { usesNesterovMomentum = newValue }
    }

    public var gradientBounds: ClosedRange<Float>? {
      get { return clipping.bounds }
      set { clipping = GradientClipping(newValue) }
    }

    public var gradientClipping: BNNS.GradientClipping {
      get { return clipping }
      set { clipping = newValue }
    }

    public var accumulatorCountMultiplier: Int { return 1 }

    public var bnnsOptimizerFunction: BNNSOptimizerFunction {
      return foreignValue(1, as: BNNSOptimizerFunction.self)
    }

    public func step(
      parameters: [BNNSNDArrayDescriptor], gradients: [BNNSNDArrayDescriptor],
      accumulators: [BNNSNDArrayDescriptor], filterParameters: BNNSFilterParameters?
    ) throws {
      let variant = withUnsafeBytes(of: sgdMomentumVariant) { $0.load(as: UInt32.self) }
      let rate = Double(learningRate)
      let carry = Double(momentum)
      let nesterov = usesNesterovMomentum
      let function = regularizationFunction
      let penalty = regularizationScale
      try BNNS.optimize(
        parameters, gradients, accumulators, multiplier: 1, clipping: clipping, scale: gradientScale
      ) { value, gradient, kept in
        let pulled = BNNS.penalized(gradient, value, function, penalty)
        // The variants differ in where the learning rate and the momentum weigh the gradient.
        let added = variant == 1 ? rate * pulled : (variant == 2 ? (1 - carry) * pulled : pulled)
        kept[0] = carry * kept[0] + added
        let step = nesterov ? added + carry * kept[0] : kept[0]
        value -= variant == 1 ? step : rate * step
      }
    }
  }

  public struct RMSPropOptimizer: BNNSOptimizer {
    public var learningRate: Float
    public var alpha: Float
    public var epsilon: Float
    public var centered: Bool
    public var momentum: Float
    public var gradientScale: Float
    public var regularizationScale: Float
    public var regularizationFunction: BNNSOptimizerRegularizationFunction
    private var clipping: BNNS.GradientClipping

    public init(
      learningRate: Float, alpha: Float, epsilon: Float, centered: Bool, momentum: Float, gradientScale: Float,
      regularizationScale: Float, clipsGradientsTo gradientBounds: ClosedRange<Float>? = nil,
      regularizationFunction: BNNSOptimizerRegularizationFunction
    ) {
      self.init(
        learningRate: learningRate, alpha: alpha, epsilon: epsilon, centered: centered, momentum: momentum,
        gradientScale: gradientScale, regularizationScale: regularizationScale,
        gradientClipping: GradientClipping(gradientBounds), regularizationFunction: regularizationFunction)
    }

    public init(
      learningRate: Float = 1e-2, alpha: Float = 0.99, epsilon: Float = 1e-8, centered: Bool,
      momentum: Float = 0, gradientScale: Float, regularizationScale: Float,
      gradientClipping: BNNS.GradientClipping, regularizationFunction: BNNSOptimizerRegularizationFunction
    ) {
      self.learningRate = learningRate
      self.alpha = alpha
      self.epsilon = epsilon
      self.centered = centered
      self.momentum = momentum
      self.gradientScale = gradientScale
      self.regularizationScale = regularizationScale
      self.regularizationFunction = regularizationFunction
      clipping = gradientClipping
    }

    public var gradientBounds: ClosedRange<Float>? {
      get { return clipping.bounds }
      set { clipping = GradientClipping(newValue) }
    }

    public var gradientClipping: BNNS.GradientClipping {
      get { return clipping }
      set { clipping = newValue }
    }

    // Mean of squares, mean of gradients and momentum, one array each.
    public var accumulatorCountMultiplier: Int { return 3 }

    public var bnnsOptimizerFunction: BNNSOptimizerFunction {
      return foreignValue(3, as: BNNSOptimizerFunction.self)
    }

    public func step(
      parameters: [BNNSNDArrayDescriptor], gradients: [BNNSNDArrayDescriptor],
      accumulators: [BNNSNDArrayDescriptor], filterParameters: BNNSFilterParameters?
    ) throws {
      let rate = Double(learningRate)
      let keep = Double(alpha)
      let small = Double(epsilon)
      let carry = Double(momentum)
      let removesMean = centered
      let function = regularizationFunction
      let penalty = regularizationScale
      try BNNS.optimize(
        parameters, gradients, accumulators, multiplier: 3, clipping: clipping, scale: gradientScale
      ) { value, gradient, kept in
        let pulled = BNNS.penalized(gradient, value, function, penalty)
        kept[0] = keep * kept[0] + (1 - keep) * pulled * pulled
        var spread = kept[0]
        if removesMean {
          kept[1] = keep * kept[1] + (1 - keep) * pulled
          spread -= kept[1] * kept[1]
        }
        let step = pulled / (max(spread, 0).squareRoot() + small)
        kept[2] = carry * kept[2] + step
        value -= rate * (carry > 0 ? kept[2] : step)
      }
    }
  }
}

extension BNNS.AdamOptimizer {
  public init(
    learningRate: Float = 0.001, beta1: Float = 0.9, beta2: Float = 0.999, timeStep: Float, epsilon: Float = 1e-8,
    gradientScale: Float, regularizationScale: Float, gradientClipping: BNNS.GradientClipping,
    regularizationFunction: BNNSOptimizerRegularizationFunction, usesAMSGrad: Bool = false
  ) {
    self.init(
      learningRate: learningRate, beta1: beta1, beta2: beta2, timeStep: timeStep, epsilon: epsilon,
      gradientScale: gradientScale, regularizationScale: regularizationScale,
      regularizationFunction: regularizationFunction)
    self.gradientClipping = gradientClipping
    self.usesAMSGrad = usesAMSGrad
  }

  public var usesAMSGrad: Bool {
    get { return largest }
    set { largest = newValue }
  }

  public var gradientClipping: BNNS.GradientClipping {
    get { return clipping }
    set { clipping = newValue }
  }
}
