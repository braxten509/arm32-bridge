// Fused layers: several neural network steps run as one layer.
//
// Used by games that combine convolution, normalization, arithmetic and quantizing into one call.
// Uses the single layers, which each step here hands its work to.
//
// Main parts, in order: the settings of each step, the steps, the chain, the layer classes.

public protocol FusableLayerParameters {}

extension BNNS {
  public struct FusedConvolutionParameters: FusableLayerParameters {
    public var type: BNNS.ConvolutionType
    public var weights: BNNSNDArrayDescriptor
    public var bias: BNNSNDArrayDescriptor?
    public var stride: (x: Int, y: Int)
    public var dilationStride: (x: Int, y: Int)
    public var groupSize: Int
    public var padding: BNNS.ConvolutionPadding

    public init(
      type: BNNS.ConvolutionType, weights: BNNSNDArrayDescriptor, bias: BNNSNDArrayDescriptor?,
      stride: (x: Int, y: Int), dilationStride: (x: Int, y: Int), groupSize: Int, padding: BNNS.ConvolutionPadding
    ) {
      self.type = type
      self.weights = weights
      self.bias = bias
      self.stride = stride
      self.dilationStride = dilationStride
      self.groupSize = groupSize
      self.padding = padding
    }
  }

  public struct FusedFullyConnectedParameters: FusableLayerParameters {
    public var weights: BNNSNDArrayDescriptor
    public var bias: BNNSNDArrayDescriptor?

    public init(weights: BNNSNDArrayDescriptor, bias: BNNSNDArrayDescriptor?) {
      self.weights = weights
      self.bias = bias
    }
  }

  public struct FusedNormalizationParameters: FusableLayerParameters {
    public var type: BNNS.NormalizationType
    public var beta: BNNSNDArrayDescriptor?
    public var gamma: BNNSNDArrayDescriptor?
    public var momentum: Float
    public var epsilon: Float
    public var activation: BNNS.ActivationFunction

    public init(
      type: BNNS.NormalizationType, beta: BNNSNDArrayDescriptor? = nil, gamma: BNNSNDArrayDescriptor? = nil,
      momentum: Float = 0, epsilon: Float, activation: BNNS.ActivationFunction
    ) {
      self.type = type
      self.beta = beta
      self.gamma = gamma
      self.momentum = momentum
      self.epsilon = epsilon
      self.activation = activation
    }
  }

  public struct FusedQuantizationParameters: FusableLayerParameters {
    public var axis: Int?
    public var scale: BNNSNDArrayDescriptor?
    public var bias: BNNSNDArrayDescriptor?

    public init(scale: BNNSNDArrayDescriptor?, bias: BNNSNDArrayDescriptor?) {
      self.scale = scale
      self.bias = bias
    }
  }

  public struct FusedDequantizationParameters: FusableLayerParameters {
    public var axis: Int?
    public var scale: BNNSNDArrayDescriptor?
    public var bias: BNNSNDArrayDescriptor?

    public init(scale: BNNSNDArrayDescriptor?, bias: BNNSNDArrayDescriptor?) {
      self.scale = scale
      self.bias = bias
    }
  }

  public struct FusedUnaryArithmeticParameters: FusableLayerParameters {
    public var inputDescriptorType: BNNS.DescriptorType
    public var outputDescriptorType: BNNS.DescriptorType
    public var function: BNNS.ArithmeticUnaryFunction

    public init(
      inputDescriptorType: BNNS.DescriptorType, outputDescriptorType: BNNS.DescriptorType,
      function: BNNS.ArithmeticUnaryFunction
    ) {
      self.inputDescriptorType = inputDescriptorType
      self.outputDescriptorType = outputDescriptorType
      self.function = function
    }
  }

  public struct FusedBinaryArithmeticParameters: FusableLayerParameters {
    public var inputADescriptorType: BNNS.DescriptorType
    public var inputBDescriptorType: BNNS.DescriptorType
    public var outputDescriptorType: BNNS.DescriptorType
    public var function: BNNS.ArithmeticBinaryFunction

    public init(
      inputADescriptorType: BNNS.DescriptorType, inputBDescriptorType: BNNS.DescriptorType,
      outputDescriptorType: BNNS.DescriptorType, function: BNNS.ArithmeticBinaryFunction
    ) {
      self.inputADescriptorType = inputADescriptorType
      self.inputBDescriptorType = inputBDescriptorType
      self.outputDescriptorType = outputDescriptorType
      self.function = function
    }
  }

  public struct FusedTernaryArithmeticParameters: FusableLayerParameters {
    public var inputADescriptorType: BNNS.DescriptorType
    public var inputBDescriptorType: BNNS.DescriptorType
    public var inputCDescriptorType: BNNS.DescriptorType
    public var outputDescriptorType: BNNS.DescriptorType
    public var function: BNNS.ArithmeticTernaryFunction

    public init(
      inputADescriptorType: BNNS.DescriptorType, inputBDescriptorType: BNNS.DescriptorType,
      inputCDescriptorType: BNNS.DescriptorType, outputDescriptorType: BNNS.DescriptorType,
      function: BNNS.ArithmeticTernaryFunction
    ) {
      self.inputADescriptorType = inputADescriptorType
      self.inputBDescriptorType = inputBDescriptorType
      self.inputCDescriptorType = inputCDescriptorType
      self.outputDescriptorType = outputDescriptorType
      self.function = function
    }
  }

  // Where one step reads and writes during a pass backward.
  struct FusedSlopes {
    var outputGradient: BNNSNDArrayDescriptor
    var inputGradients: [BNNSNDArrayDescriptor]
    var parameterGradients: [BNNSNDArrayDescriptor]

    func parameter(_ index: Int) -> BNNSNDArrayDescriptor? {
      return index < parameterGradients.count ? parameterGradients[index] : nil
    }
  }

  private static func run(
    _ step: FusableLayerParameters, _ inputs: [BNNSNDArrayDescriptor], _ output: BNNSNDArrayDescriptor,
    batch: Int, phase: BNNS.LearningPhase, backward: FusedSlopes?
  ) throws {
    let input = inputs[0]
    switch step {
    case let settings as FusedConvolutionParameters:
      guard let layer = ConvolutionLayer(
        type: settings.type, input: input, weights: settings.weights, output: output, bias: settings.bias,
        padding: settings.padding, activation: .identity, groupCount: settings.groupSize, stride: settings.stride,
        dilationStride: settings.dilationStride)
      else { throw BNNS.Error.unableToCreateLayer }
      guard let slopes = backward else { return try layer.apply(batchSize: batch, input: input, output: output) }
      try layer.applyBackward(
        batchSize: batch, input: input, output: output, outputGradient: slopes.outputGradient,
        generatingInputGradient: slopes.inputGradients[0], generatingWeightsGradient: slopes.parameter(0),
        generatingBiasGradient: slopes.parameter(1))
    case let settings as FusedFullyConnectedParameters:
      guard let layer = FullyConnectedLayer(
        input: input, output: output, weights: settings.weights, bias: settings.bias, activation: .identity)
      else { throw BNNS.Error.unableToCreateLayer }
      guard let slopes = backward else { return try layer.apply(batchSize: batch, input: input, output: output) }
      try layer.applyBackward(
        batchSize: batch, input: input, output: output, outputGradient: slopes.outputGradient,
        generatingInputGradient: slopes.inputGradients[0], generatingWeightsGradient: slopes.parameter(0),
        generatingBiasGradient: slopes.parameter(1))
    case let settings as FusedNormalizationParameters:
      var missing = input
      missing.data = nil
      guard let layer = NormalizationLayer(
        type: settings.type, input: input, output: output, beta: settings.beta ?? missing,
        gamma: settings.gamma ?? missing, momentum: settings.momentum, epsilon: settings.epsilon,
        activation: settings.activation)
      else { throw BNNS.Error.unableToCreateLayer }
      guard let slopes = backward else {
        return try layer.apply(batchSize: batch, input: input, output: output, for: phase)
      }
      try layer.applyBackward(
        batchSize: batch, input: input, output: output, outputGradient: slopes.outputGradient,
        generatingInputGradient: slopes.inputGradients[0],
        generatingBetaGradient: settings.beta == nil ? nil : slopes.parameter(0),
        generatingGammaGradient: settings.gamma == nil ? nil : slopes.parameter(settings.beta == nil ? 0 : 1))
    case let settings as FusedQuantizationParameters:
      guard let slopes = backward else {
        return try quantize(
          batchSize: batch, input: input, output: output, axis: settings.axis, scale: settings.scale,
          bias: settings.bias)
      }
      try quantize(
        batchSize: batch, input: slopes.outputGradient, output: slopes.inputGradients[0], axis: settings.axis,
        scale: settings.scale, bias: nil)
    case let settings as FusedDequantizationParameters:
      guard let slopes = backward else {
        return try dequantize(
          batchSize: batch, input: input, output: output, axis: settings.axis, scale: settings.scale,
          bias: settings.bias)
      }
      try dequantize(
        batchSize: batch, input: slopes.outputGradient, output: slopes.inputGradients[0], axis: settings.axis,
        scale: settings.scale, bias: nil)
    default:
      try runArithmetic(step, inputs, output, batch: batch, backward: backward)
    }
  }

  private static func runArithmetic(
    _ step: FusableLayerParameters, _ inputs: [BNNSNDArrayDescriptor], _ output: BNNSNDArrayDescriptor,
    batch: Int, backward: FusedSlopes?
  ) throws {
    let types: [BNNS.DescriptorType]
    let function: ([Double]) -> Double
    switch step {
    case let settings as FusedUnaryArithmeticParameters:
      types = [settings.inputDescriptorType]
      function = { settings.function.value($0[0]) }
    case let settings as FusedBinaryArithmeticParameters:
      types = [settings.inputADescriptorType, settings.inputBDescriptorType]
      function = { settings.function.value($0[0], $0[1]) }
    case let settings as FusedTernaryArithmeticParameters:
      types = [settings.inputADescriptorType, settings.inputBDescriptorType, settings.inputCDescriptorType]
      function = { settings.function.value($0[0], $0[1], $0[2]) }
    default:
      throw BNNS.Error.unableToCreateLayer
    }
    guard types.count == inputs.count else { throw BNNS.Error.unableToCreateLayer }
    let shape = output.dimensions
    let arguments = zip(inputs, types).map { ArithmeticArgument($0.0, $0.1, output: shape) }
    let walk = ArithmeticWalk(arguments: arguments, output: shape, activation: .identity, function: function)
    guard let slopes = backward else { return walk.forward(inputs, into: output, batch: batch) }
    walk.backward(inputs, change: slopes.outputGradient, into: slopes.inputGradients, batch: batch)
  }

  // How many parameter gradients one step fills: one for each parameter array it was given.
  private static func gradientCount(_ step: FusableLayerParameters) -> Int {
    switch step {
    case let settings as FusedConvolutionParameters: return settings.bias == nil ? 1 : 2
    case let settings as FusedFullyConnectedParameters: return settings.bias == nil ? 1 : 2
    case let settings as FusedNormalizationParameters:
      return (settings.beta == nil ? 0 : 1) + (settings.gamma == nil ? 0 : 1)
    default: return 0
    }
  }

  public class FusedLayer: BNNS.Layer {
    private let steps: [FusableLayerParameters]

    init(steps: [FusableLayerParameters]) {
      self.steps = steps
      super.init()
    }

    // Steps before the one that multiplies keep the input's shape, the others give the output's.
    private func temporaries(
      _ input: BNNSNDArrayDescriptor, _ output: BNNSNDArrayDescriptor, batch: Int
    ) -> [BNNSNDArrayDescriptor] {
      var multiplied = false
      return steps.dropLast().map { step in
        if step is FusedConvolutionParameters || step is FusedFullyConnectedParameters { multiplied = true }
        let shape = multiplied ? output.shape : input.shape
        return BNNSNDArrayDescriptor.allocateUninitialized(scalarType: Float.self, shape: shape, batchSize: batch)
      }
    }

    func forward(
      _ inputs: [BNNSNDArrayDescriptor], _ output: BNNSNDArrayDescriptor, batch: Int, phase: BNNS.LearningPhase
    ) throws {
      guard !steps.isEmpty, inputs.allSatisfy({ $0.data != nil }), output.data != nil else {
        throw BNNS.Error.arrayDescriptorInvalidData
      }
      let stores = temporaries(inputs[0], output, batch: batch)
      defer { stores.forEach { $0.deallocate() } }
      var given = inputs
      for (number, step) in steps.enumerated() {
        let target = number < stores.count ? stores[number] : output
        try BNNS.run(step, given, target, batch: batch, phase: phase, backward: nil)
        given = [target]
      }
    }

    func backward(
      _ inputs: [BNNSNDArrayDescriptor], _ output: BNNSNDArrayDescriptor, batch: Int,
      outputGradient: BNNSNDArrayDescriptor, inputGradients: [BNNSNDArrayDescriptor],
      parameterGradients: [BNNSNDArrayDescriptor]
    ) throws {
      guard !steps.isEmpty, inputs.allSatisfy({ $0.data != nil }) else {
        throw BNNS.Error.arrayDescriptorInvalidData
      }
      let stores = temporaries(inputs[0], output, batch: batch)
      let changes = temporaries(inputs[0], output, batch: batch)
      defer { (stores + changes).forEach { $0.deallocate() } }
      var given = [inputs]
      for (number, step) in steps.dropLast().enumerated() {
        try BNNS.run(step, given[number], stores[number], batch: batch, phase: .training, backward: nil)
        given.append([stores[number]])
      }
      var change = outputGradient
      var end = steps.reduce(0) { $0 + BNNS.gradientCount($1) }
      for number in steps.indices.reversed() {
        let step = steps[number]
        let start = end - BNNS.gradientCount(step)
        let own = start < parameterGradients.count
          ? Array(parameterGradients[start ..< min(end, parameterGradients.count)]) : []
        end = start
        let targets = number == 0 ? inputGradients : [changes[number - 1]]
        let written = number < stores.count ? stores[number] : output
        let slopes = BNNS.FusedSlopes(outputGradient: change, inputGradients: targets, parameterGradients: own)
        try BNNS.run(step, given[number], written, batch: batch, phase: .training, backward: slopes)
        change = targets[0]
      }
    }

    public func apply(
      batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      for learningPhase: BNNS.LearningPhase
    ) throws {
      try forward([input], output, batch: batchSize, phase: learningPhase)
    }

    public func applyBackward(
      batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      outputGradient: BNNSNDArrayDescriptor, generatingInputGradient inputGradient: BNNSNDArrayDescriptor,
      generatingParameterGradients parameterGradients: [BNNSNDArrayDescriptor]
    ) throws {
      try backward(
        [input], output, batch: batchSize, outputGradient: outputGradient, inputGradients: [inputGradient],
        parameterGradients: parameterGradients)
    }
  }

  public class FusedConvolutionNormalizationLayer: BNNS.FusedLayer {
    public convenience init?(
      input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, convolutionWeights: BNNSNDArrayDescriptor,
      convolutionBias: BNNSNDArrayDescriptor?, convolutionStride: (x: Int, y: Int),
      convolutionDilationStride: (x: Int, y: Int), convolutionPadding: BNNS.ConvolutionPadding,
      normalization: BNNS.NormalizationType, normalizationBeta: BNNSNDArrayDescriptor,
      normalizationGamma: BNNSNDArrayDescriptor, normalizationMomentum: Float, normalizationEpsilon: Float,
      normalizationActivation: BNNS.ActivationFunction, filterParameters: BNNSFilterParameters? = nil
    ) {
      guard input.sampleCount > 0, output.sampleCount > 0 else { return nil }
      self.init(steps: [
        FusedConvolutionParameters(
          type: .standard, weights: convolutionWeights, bias: convolutionBias, stride: convolutionStride,
          dilationStride: convolutionDilationStride, groupSize: 1, padding: convolutionPadding),
        FusedNormalizationParameters(
          type: normalization, beta: normalizationBeta, gamma: normalizationGamma,
          momentum: normalizationMomentum, epsilon: normalizationEpsilon, activation: normalizationActivation)
      ])
    }
  }

  public class FusedFullyConnectedNormalizationLayer: BNNS.FusedLayer {
    public convenience init?(
      input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, fullyConnectedWeights: BNNSNDArrayDescriptor,
      fullyConnectedBias: BNNSNDArrayDescriptor?, normalization: BNNS.NormalizationType,
      normalizationBeta: BNNSNDArrayDescriptor, normalizationGamma: BNNSNDArrayDescriptor,
      normalizationMomentum: Float, normalizationEpsilon: Float,
      normalizationActivation: BNNS.ActivationFunction, filterParameters: BNNSFilterParameters? = nil
    ) {
      guard input.sampleCount > 0, output.sampleCount > 0 else { return nil }
      self.init(steps: [
        FusedFullyConnectedParameters(weights: fullyConnectedWeights, bias: fullyConnectedBias),
        FusedNormalizationParameters(
          type: normalization, beta: normalizationBeta, gamma: normalizationGamma,
          momentum: normalizationMomentum, epsilon: normalizationEpsilon, activation: normalizationActivation)
      ])
    }
  }

  public class FusedParametersLayer: BNNS.FusedLayer {
    public convenience init?(
      input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, fusedLayerParameters: [any FusableLayerParameters],
      filterParameters: BNNSFilterParameters? = nil
    ) {
      guard !fusedLayerParameters.isEmpty, input.sampleCount > 0, output.sampleCount > 0 else { return nil }
      self.init(steps: fusedLayerParameters)
    }
  }
}

extension BNNS.FusedParametersLayer {
  public convenience init?(
    inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    fusedLayerParameters: [any FusableLayerParameters], filterParameters: BNNSFilterParameters? = nil
  ) {
    guard fusedLayerParameters.first is BNNS.FusedBinaryArithmeticParameters else { return nil }
    self.init(steps: fusedLayerParameters)
  }

  public func apply(
    batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    for learningPhase: BNNS.LearningPhase
  ) throws {
    try forward([inputA, inputB], output, batch: batchSize, phase: learningPhase)
  }

  public func applyBackward(
    batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    outputGradient: BNNSNDArrayDescriptor, generatingInputAGradient inputAGradient: BNNSNDArrayDescriptor,
    generatingInputBGradient inputBGradient: BNNSNDArrayDescriptor,
    generatingParameterGradients parameterGradients: [BNNSNDArrayDescriptor]
  ) throws {
    try backward(
      [inputA, inputB], output, batch: batchSize, outputGradient: outputGradient,
      inputGradients: [inputAGradient, inputBGradient], parameterGradients: parameterGradients)
  }

  public convenience init?(
    inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, inputC: BNNSNDArrayDescriptor,
    output: BNNSNDArrayDescriptor, fusedLayerParameters: [any FusableLayerParameters],
    filterParameters: BNNSFilterParameters? = nil
  ) {
    guard fusedLayerParameters.first is BNNS.FusedTernaryArithmeticParameters else { return nil }
    self.init(steps: fusedLayerParameters)
  }

  public func apply(
    batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, inputC: BNNSNDArrayDescriptor,
    output: BNNSNDArrayDescriptor, for learningPhase: BNNS.LearningPhase
  ) throws {
    try forward([inputA, inputB, inputC], output, batch: batchSize, phase: learningPhase)
  }

  public func applyBackward(
    batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, inputC: BNNSNDArrayDescriptor,
    output: BNNSNDArrayDescriptor, outputGradient: BNNSNDArrayDescriptor,
    generatingInputAGradient inputAGradient: BNNSNDArrayDescriptor,
    generatingInputBGradient inputBGradient: BNNSNDArrayDescriptor,
    generatingInputCGradient inputCGradient: BNNSNDArrayDescriptor,
    generatingParameterGradients parameterGradients: [BNNSNDArrayDescriptor]
  ) throws {
    try backward(
      [inputA, inputB, inputC], output, batch: batchSize, outputGradient: outputGradient,
      inputGradients: [inputAGradient, inputBGradient, inputCGradient], parameterGradients: parameterGradients)
  }
}
