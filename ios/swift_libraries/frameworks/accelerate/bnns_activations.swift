// The activation functions of neural networks: their values and their slopes.
//
// Used by activation layers, the other layers that end in an activation, and compiled graphs.
// Uses nothing beyond double precision math.
//
// Main parts, in order: the functions, the C form, one value at a time, whole samples, slopes.

import Foundation

extension BNNS {
  public enum ActivationFunction {
    case identity
    case rectifiedLinear
    case leakyRectifiedLinear(alpha: Float)
    case sigmoid
    case logSigmoid
    case tanh
    case scaledTanh(alpha: Float, beta: Float)
    case abs
    case linear(alpha: Float)
    case clamp(bounds: ClosedRange<Float>)
    case softmax
    case geluApproximation(alpha: Float, beta: Float)
    case geluApproximation2(alpha: Float, beta: Float)
    case gumbel(alpha: Float, beta: Float)
    case gumbelMax(alpha: Float, beta: Float)
    case hardSigmoid(alpha: Float, beta: Float)
    case softplus(alpha: Float, beta: Float)
    case softsign
    case elu(alpha: Float)
    case selu
    case celu(alpha: Float)
    case clampedLeakyRectifiedLinear(alpha: Float, beta: Float)
    case linearWithBias(alpha: Float, beta: Float)
    case logSoftmax
    case hardShrink(alpha: Float)
    case softShrink(alpha: Float)
    case tanhShrink
    case threshold(alpha: Float, beta: Float)
    case hardSwish(alpha: Float, beta: Float)
    case silu

    public var bnnsActivation: BNNSActivation {
      let parts = numbers
      return BNNSActivation(
        function: foreignValue(parts.number, as: BNNSActivationFunction.self), alpha: parts.alpha, beta: parts.beta)
    }

    private var numbers: (number: Int, alpha: Float, beta: Float) {
      switch self {
      case .identity: return (0, .nan, .nan)
      case .rectifiedLinear: return (1, .nan, .nan)
      case .leakyRectifiedLinear(let alpha): return (2, alpha, .nan)
      case .sigmoid: return (3, .nan, .nan)
      case .tanh: return (4, .nan, .nan)
      case .scaledTanh(let alpha, let beta): return (5, alpha, beta)
      case .abs: return (6, .nan, .nan)
      case .linear(let alpha): return (7, alpha, .nan)
      case .clamp(let bounds): return (8, bounds.lowerBound, bounds.upperBound)
      case .softmax: return (11, .nan, .nan)
      case .geluApproximation(let alpha, let beta): return (12, alpha, beta)
      case .linearWithBias(let alpha, let beta): return (13, alpha, beta)
      case .logSoftmax: return (14, .nan, .nan)
      case .logSigmoid: return (15, .nan, .nan)
      case .selu: return (16, .nan, .nan)
      case .celu(let alpha): return (17, alpha, .nan)
      case .hardShrink(let alpha): return (18, alpha, .nan)
      case .softShrink(let alpha): return (19, alpha, .nan)
      case .tanhShrink: return (20, .nan, .nan)
      case .threshold(let alpha, let beta): return (21, alpha, beta)
      case .hardSigmoid(let alpha, let beta): return (22, alpha, beta)
      case .softplus(let alpha, let beta): return (23, alpha, beta)
      case .softsign: return (24, .nan, .nan)
      case .elu(let alpha): return (25, alpha, .nan)
      case .clampedLeakyRectifiedLinear(let alpha, let beta): return (26, alpha, beta)
      case .gumbel(let alpha, let beta): return (27, alpha, beta)
      case .gumbelMax(let alpha, let beta): return (28, alpha, beta)
      case .geluApproximation2(let alpha, let beta): return (29, alpha, beta)
      case .hardSwish(let alpha, let beta): return (30, alpha, beta)
      case .silu: return (31, .nan, .nan)
      }
    }

    // The value for one input; functions that look at a whole sample answer the input.
    func value(_ x: Double) -> Double {
      let logistic = { (input: Double) in 1 / (1 + Swift._exp(-input)) }
      switch self {
      case .identity, .softmax, .logSoftmax, .gumbel, .gumbelMax: return x
      case .rectifiedLinear: return max(x, 0)
      case .leakyRectifiedLinear(let alpha): return x < 0 ? Double(alpha) * x : x
      case .sigmoid: return logistic(x)
      case .logSigmoid: return -Foundation.log1p(Swift._exp(-x))
      case .tanh: return Foundation.tanh(x)
      case .scaledTanh(let alpha, let beta): return Double(alpha) * Foundation.tanh(Double(beta) * x)
      case .abs: return Swift.abs(x)
      case .linear(let alpha): return Double(alpha) * x
      case .clamp(let bounds): return min(max(x, Double(bounds.lowerBound)), Double(bounds.upperBound))
      case .geluApproximation(let alpha, let beta):
        return Double(alpha) * x * (1 + Foundation.tanh(Double(beta) * (x + 0.044715 * x * x * x)))
      case .geluApproximation2(let alpha, let beta):
        return Double(alpha) * x * logistic(Double(beta) * x)
      case .hardSigmoid(let alpha, let beta): return min(max(Double(alpha) * x + Double(beta), 0), 1)
      case .softplus(let alpha, let beta):
        let scaled = Double(beta) * x
        let grown = scaled > 30 ? scaled : Foundation.log1p(Swift._exp(scaled))
        return Double(alpha) * grown
      case .softsign: return x / (1 + Swift.abs(x))
      case .elu(let alpha): return x > 0 ? x : Double(alpha) * Foundation.expm1(x)
      case .selu:
        let scale = 1.0507009873554805
        return scale * (x > 0 ? x : 1.6732632423543772 * Foundation.expm1(x))
      case .celu(let alpha): return x > 0 ? x : Double(alpha) * Foundation.expm1(x / Double(alpha))
      case .clampedLeakyRectifiedLinear(let alpha, let beta):
        return min(x > 0 ? x : Double(alpha) * x, Double(beta))
      case .linearWithBias(let alpha, let beta): return Double(alpha) * x + Double(beta)
      case .hardShrink(let alpha): return Swift.abs(x) > Double(alpha) ? x : 0
      case .softShrink(let alpha):
        return x > Double(alpha) ? x - Double(alpha) : (x < -Double(alpha) ? x + Double(alpha) : 0)
      case .tanhShrink: return x - Foundation.tanh(x)
      case .threshold(let alpha, let beta): return x > Double(alpha) ? x : Double(beta)
      case .hardSwish(let alpha, let beta): return x * min(max(Double(alpha) * x + Double(beta), 0), 1)
      case .silu: return x * logistic(x)
      }
    }

    private func noisy(_ sample: [Double], seed: Float, temperature: Float) -> [Double] {
      var state = UInt64(seed.bitPattern) | 1
      let heat = temperature > 0 ? Double(temperature) : 1
      return sample.map { x in
        state = state &* 6364136223846793005 &+ 1442695040888963407
        let uniform = (Double(state >> 11) + 0.5) / 9007199254740992
        return (x - Swift._log(-Swift._log(uniform))) / heat
      }
    }

    func apply(_ sample: [Double]) -> [Double] {
      switch self {
      case .softmax: return softmaxValues(sample)
      case .logSoftmax:
        let top = sample.max() ?? 0
        let total = Swift._log(sample.reduce(0) { $0 + Swift._exp($1 - top) })
        return sample.map { $0 - top - total }
      case .gumbel(let alpha, let beta): return softmaxValues(noisy(sample, seed: alpha, temperature: beta))
      case .gumbelMax(let alpha, let beta):
        let values = noisy(sample, seed: alpha, temperature: beta)
        let top = values.max()
        return values.map { $0 == top ? 1 : 0 }
      default: return sample.map { value($0) }
      }
    }

    // How the input should change, given how the output should change.
    func gradient(_ sample: [Double], _ outputGradient: [Double]) -> [Double] {
      switch self {
      case .softmax, .gumbel:
        let shares = apply(sample)
        let overlap = zip(shares, outputGradient).reduce(0) { $0 + $1.0 * $1.1 }
        return zip(shares, outputGradient).map { $0.0 * ($0.1 - overlap) }
      case .logSoftmax:
        let shares = softmaxValues(sample)
        let total = outputGradient.reduce(0, +)
        return zip(shares, outputGradient).map { $0.1 - $0.0 * total }
      case .gumbelMax: return sample.map { _ in 0 }
      default:
        let step = 1e-6
        return zip(sample, outputGradient).map { x, change in
          (value(x + step) - value(x - step)) / (2 * step) * change
        }
      }
    }
  }
}

func softmaxValues(_ sample: [Double]) -> [Double] {
  let top = sample.max() ?? 0
  let grown = sample.map { Swift._exp($0 - top) }
  let total = grown.reduce(0, +)
  return total == 0 ? grown : grown.map { $0 / total }
}
