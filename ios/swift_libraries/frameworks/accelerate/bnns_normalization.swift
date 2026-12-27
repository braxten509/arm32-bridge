// Batch, instance, layer and group normalization: shifting and scaling values to a standard spread.
//
// Used by games that run or train small neural networks.
// Uses the layer base class, the activation functions and array descriptors.
//
// Main parts, in order: kinds, the layer, forward, backward.

extension BNNS {
  public enum NormalizationType {
    case batch(movingMean: BNNSNDArrayDescriptor?, movingVariance: BNNSNDArrayDescriptor?)
    case instance(movingMean: BNNSNDArrayDescriptor?, movingVariance: BNNSNDArrayDescriptor?)
    case layer(normalizationAxis: Int)
    case group(groupCount: Int)
  }

  public class NormalizationLayer: BNNS.Layer {
    private let type: BNNS.NormalizationType
    private let beta: BNNSNDArrayDescriptor
    private let gamma: BNNSNDArrayDescriptor
    private let momentum: Double
    private let epsilon: Double
    private let activation: BNNS.ActivationFunction

    public convenience init?(
      type normalization: BNNS.NormalizationType, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      beta: BNNSNDArrayDescriptor, gamma: BNNSNDArrayDescriptor, momentum: Float = 0, epsilon: Float,
      activation: BNNS.ActivationFunction, filterParameters: BNNSFilterParameters? = nil
    ) {
      guard input.sampleCount == output.sampleCount else { return nil }
      self.init(
        normalization, beta: beta, gamma: gamma, momentum: Double(momentum), epsilon: Double(epsilon),
        activation: activation)
    }

    init(
      _ type: BNNS.NormalizationType, beta: BNNSNDArrayDescriptor, gamma: BNNSNDArrayDescriptor, momentum: Double,
      epsilon: Double, activation: BNNS.ActivationFunction
    ) {
      self.type = type
      self.beta = beta
      self.gamma = gamma
      self.momentum = momentum
      self.epsilon = epsilon
      self.activation = activation
      super.init()
    }

    // The sets of positions that share a mean and variance, and which scale each position uses.
    private func sets(_ dimensions: [Int], batch: Int) -> (groups: [[Int]], scale: [Int]) {
      let sample = product(dimensions)
      let size = dimensions + [1, 1, 1]
      switch type {
      case .batch:
        let channels = size[dimensions.count > 1 ? dimensions.count - 1 : 0]
        let area = sample / channels
        let groups = (0 ..< channels).map { channel in
          (0 ..< batch).flatMap { one in (0 ..< area).map { one * sample + channel * area + $0 } }
        }
        return (groups, (0 ..< sample * batch).map { $0 % sample / area })
      case .instance:
        let channels = size[dimensions.count > 1 ? dimensions.count - 1 : 0]
        let area = sample / channels
        let groups = (0 ..< batch * channels).map { index in (0 ..< area).map { index * area + $0 } }
        return (groups, (0 ..< sample * batch).map { $0 % sample / area })
      case .layer(let normalizationAxis):
        let inner = product(Array(dimensions.prefix(normalizationAxis)))
        let normalized = sample / max(inner, 1)
        let groups = (0 ..< batch * inner).map { index -> [Int] in
          let start = index / inner * sample + index % inner
          return (0 ..< normalized).map { start + $0 * inner }
        }
        return (groups, (0 ..< sample * batch).map { $0 % sample / max(inner, 1) })
      case .group(let groupCount):
        let channels = size[dimensions.count > 1 ? dimensions.count - 1 : 0]
        let area = sample / channels
        let count = max(groupCount, 1)
        let length = sample / count
        let groups = (0 ..< batch * count).map { index in (0 ..< length).map { index * length + $0 } }
        return (groups, (0 ..< sample * batch).map { $0 % sample / area })
      }
    }

    private var moving: (mean: BNNSNDArrayDescriptor?, variance: BNNSNDArrayDescriptor?) {
      switch type {
      case .batch(let mean, let variance), .instance(let mean, let variance): return (mean, variance)
      case .layer, .group: return (nil, nil)
      }
    }

    private struct Statistics {
      var groups: [[Int]]
      var scale: [Int]
      var means: [Double]
      var variances: [Double]
    }

    // Training uses the batch's own spread; inference uses the moving one when there is one.
    private func statistics(
      _ values: [Double], _ dimensions: [Int], batch: Int, training: Bool
    ) -> Statistics {
      let parts = sets(dimensions, batch: batch)
      var means = parts.groups.map { group in group.reduce(0) { $0 + values[$1] } / Double(max(group.count, 1)) }
      var variances = zip(parts.groups, means).map { group, mean in
        group.reduce(0) { $0 + (values[$1] - mean) * (values[$1] - mean) } / Double(max(group.count, 1))
      }
      let kept = moving
      if let meanStore = kept.mean, let varianceStore = kept.variance {
        let storedMeans = meanStore.values()
        let storedVariances = varianceStore.values()
        let channels = storedMeans.count
        if training && channels == means.count && storedVariances.count == channels {
          meanStore.setValues(zip(storedMeans, means).map { momentum * $0 + (1 - momentum) * $1 })
          varianceStore.setValues(zip(storedVariances, variances).map { momentum * $0 + (1 - momentum) * $1 })
        } else if !training && channels > 0 && storedVariances.count == channels {
          means = means.indices.map { storedMeans[$0 % channels] }
          variances = variances.indices.map { storedVariances[$0 % channels] }
        }
      }
      return Statistics(groups: parts.groups, scale: parts.scale, means: means, variances: variances)
    }

    private func normalized(_ values: [Double], _ found: Statistics) -> [Double] {
      let gains = gamma.values()
      let shifts = beta.values()
      var result = values
      for (number, group) in found.groups.enumerated() {
        let spread = (found.variances[number] + epsilon).squareRoot()
        for place in group {
          let scale = found.scale[place]
          let gain = gains.isEmpty ? 1 : gains[scale % gains.count]
          let shift = shifts.isEmpty ? 0 : shifts[scale % shifts.count]
          result[place] = (values[place] - found.means[number]) / spread * gain + shift
        }
      }
      return result
    }

    public func apply(
      batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      for learningPhase: BNNS.LearningPhase
    ) throws {
      let values = input.values(samples: batchSize)
      let found = statistics(values, input.dimensions, batch: batchSize, training: learningPhase == .training)
      let result = eachSample(normalized(values, found), batchSize: batchSize) { activation.apply($0) }
      output.setValues(result, samples: batchSize)
    }

    public func applyBackward(
      batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      outputGradient: BNNSNDArrayDescriptor, generatingInputGradient inputGradient: BNNSNDArrayDescriptor,
      generatingBetaGradient betaGradient: BNNSNDArrayDescriptor? = nil,
      generatingGammaGradient gammaGradient: BNNSNDArrayDescriptor? = nil
    ) throws {
      let values = input.values(samples: batchSize)
      let found = statistics(values, input.dimensions, batch: batchSize, training: false)
      let exact = statisticsWithoutMoving(values, found)
      let before = normalized(values, exact)
      let changes = activationSlopes(before, outputGradient.values(samples: batchSize), batch: batchSize)
      let gains = gamma.values()
      var result = values
      var shiftChange = [Double](repeating: 0, count: beta.sampleCount)
      var gainChange = [Double](repeating: 0, count: gamma.sampleCount)
      for (number, group) in exact.groups.enumerated() {
        let spread = (exact.variances[number] + epsilon).squareRoot()
        let count = Double(max(group.count, 1))
        var scaled: [Double] = []
        for place in group {
          let scale = exact.scale[place]
          if !shiftChange.isEmpty { shiftChange[scale % shiftChange.count] += changes[place] }
          let centered = (values[place] - exact.means[number]) / spread
          if !gainChange.isEmpty { gainChange[scale % gainChange.count] += changes[place] * centered }
          scaled.append(changes[place] * (gains.isEmpty ? 1 : gains[scale % gains.count]))
        }
        let meanChange = scaled.reduce(0, +) / count
        var overlap = 0.0
        for (index, place) in group.enumerated() {
          overlap += scaled[index] * (values[place] - exact.means[number]) / spread
        }
        overlap /= count
        for (index, place) in group.enumerated() {
          let centered = (values[place] - exact.means[number]) / spread
          result[place] = (scaled[index] - meanChange - centered * overlap) / spread
        }
      }
      inputGradient.setValues(result, samples: batchSize)
      betaGradient?.setValues(shiftChange)
      gammaGradient?.setValues(gainChange)
    }

    // Gradients are taken for the batch's own mean and variance, as in training.
    private func statisticsWithoutMoving(_ values: [Double], _ found: Statistics) -> Statistics {
      var result = found
      result.means = found.groups.map { group in
        group.reduce(0) { $0 + values[$1] } / Double(max(group.count, 1))
      }
      result.variances = zip(found.groups, result.means).map { group, mean in
        group.reduce(0) { $0 + (values[$1] - mean) * (values[$1] - mean) } / Double(max(group.count, 1))
      }
      return result
    }

    private func activationSlopes(_ before: [Double], _ changes: [Double], batch: Int) -> [Double] {
      let size = before.count / max(batch, 1)
      var result: [Double] = []
      for one in 0 ..< batch {
        let range = one * size ..< (one + 1) * size
        result += activation.gradient(Array(before[range]), Array(changes[range]))
      }
      return result
    }
  }
}
