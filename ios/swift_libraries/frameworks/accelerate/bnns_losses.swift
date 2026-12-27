// Loss functions of neural network training: how wrong a result is and which way to change it.
//
// Used by games that train or check small neural networks.
// Uses the index math and array descriptors.
//
// Main parts, in order: the functions, the reductions, one group at a time, the object finding loss, the layer.

import Foundation

extension BNNS {
  public enum LossFunction {
    public struct YoloParameters {
      public let huberDelta: Float
      public let gridColumnCount: Int
      public let gridRowsCount: Int
      public let anchorBoxCount: Int
      public let anchorBoxSize: Int
      public let rescore: Bool
      public let xyScale: Float
      public let whScale: Float
      public let objectScale: Float
      public let noObjectScale: Float
      public let classificationScale: Float
      public let objectMinimumIoU: Float
      public let noObjectMaximumIoU: Float
      public let anchorsData: UnsafeMutablePointer<Float>

      public init(
        huberDelta: Float, gridColumnCount: Int, gridRowsCount: Int, anchorBoxCount: Int, anchorBoxSize: Int,
        rescore: Bool, xyScale: Float, whScale: Float, objectScale: Float, noObjectScale: Float,
        classificationScale: Float, objectMinimumIoU: Float, noObjectMaximumIoU: Float,
        anchorsData: UnsafeMutablePointer<Float>
      ) {
        self.huberDelta = huberDelta
        self.gridColumnCount = gridColumnCount
        self.gridRowsCount = gridRowsCount
        self.anchorBoxCount = anchorBoxCount
        self.anchorBoxSize = anchorBoxSize
        self.rescore = rescore
        self.xyScale = xyScale
        self.whScale = whScale
        self.objectScale = objectScale
        self.noObjectScale = noObjectScale
        self.classificationScale = classificationScale
        self.objectMinimumIoU = objectMinimumIoU
        self.noObjectMaximumIoU = noObjectMaximumIoU
        self.anchorsData = anchorsData
      }
    }

    case softmaxCrossEntropy(labelSmoothing: Float)
    case sigmoidCrossEntropy(labelSmoothing: Float)
    case huber(huberDelta: Float)
    case yolo(parameters: BNNS.LossFunction.YoloParameters)
    case meanSquareError
    case log
    case cosineDistance
    case hinge
    case meanAbsoluteError
    case categoricalCrossEntropy

    public var bnnsLossFunction: BNNSLossFunction {
      let number: Int
      switch self {
      case .softmaxCrossEntropy: number = 1
      case .sigmoidCrossEntropy: number = 2
      case .log: number = 3
      case .meanSquareError: number = 4
      case .huber: number = 5
      case .cosineDistance: number = 6
      case .hinge: number = 7
      case .meanAbsoluteError: number = 8
      case .yolo: number = 9
      case .categoricalCrossEntropy: number = 10
      }
      return foreignValue(number, as: BNNSLossFunction.self)
    }

    // Whether one loss value covers all classes of a position.
    var coversClasses: Bool {
      switch self {
      case .softmaxCrossEntropy, .categoricalCrossEntropy, .cosineDistance: return true
      default: return false
      }
    }

    // The loss values of one group of predictions and the slope of their sum along each prediction.
    func measure(_ values: [Double], _ targets: [Double]) -> (losses: [Double], slopes: [Double]) {
      let tiny = 1e-7
      let pairs = Array(zip(values, targets))
      switch self {
      case .softmaxCrossEntropy(let labelSmoothing):
        let smoothing = Double(labelSmoothing)
        let wanted = targets.map { $0 * (1 - smoothing) + smoothing / Double(Swift.max(targets.count, 1)) }
        let shares = softmaxValues(values)
        let loss = zip(shares, wanted).reduce(0) { $0 - $1.1 * Swift._log(Swift.max($1.0, 1e-30)) }
        return ([loss], zip(shares, wanted).map { $0.0 - $0.1 })
      case .categoricalCrossEntropy:
        let loss = pairs.reduce(0) { $0 - $1.1 * Swift._log(Swift.max($1.0, tiny)) }
        return ([loss], pairs.map { -$0.1 / Swift.max($0.0, tiny) })
      case .cosineDistance:
        return ([1 - pairs.reduce(0) { $0 + $1.0 * $1.1 }], targets.map { -$0 })
      case .sigmoidCrossEntropy(let labelSmoothing):
        let smoothing = Double(labelSmoothing)
        let wanted = targets.map { $0 * (1 - smoothing) + 0.5 * smoothing }
        let losses = zip(values, wanted).map { x, z in
          Swift.max(x, 0) - x * z + Foundation.log1p(Swift._exp(-Swift.abs(x)))
        }
        return (losses, zip(values, wanted).map { 1 / (1 + Swift._exp(-$0.0)) - $0.1 })
      case .huber(let huberDelta):
        let parts = pairs.map { BNNS.huberLoss($0.0 - $0.1, Double(huberDelta)) }
        return (parts.map { $0.loss }, parts.map { $0.slope })
      case .meanSquareError:
        return (pairs.map { ($0.0 - $0.1) * ($0.0 - $0.1) }, pairs.map { 2 * ($0.0 - $0.1) })
      case .log:
        let losses = pairs.map { x, z in
          -z * Swift._log(x + tiny) - (1 - z) * Swift._log(1 - x + tiny)
        }
        return (losses, pairs.map { -$0.1 / ($0.0 + tiny) + (1 - $0.1) / (1 - $0.0 + tiny) })
      case .meanAbsoluteError:
        let slopes = pairs.map { $0.0 > $0.1 ? 1.0 : ($0.0 < $0.1 ? -1.0 : 0) }
        return (pairs.map { Swift.abs($0.0 - $0.1) }, slopes)
      case .hinge:
        let losses = pairs.map { Swift.max(0, 1 - (2 * $0.1 - 1) * $0.0) }
        let slopes = pairs.map { pair -> Double in
          let sign = 2 * pair.1 - 1
          return 1 - sign * pair.0 > 0 ? -sign : 0
        }
        return (losses, slopes)
      case .yolo:
        return (values.map { _ in 0 }, values.map { _ in 0 })
      }
    }
  }

  public enum LossReduction {
    case none
    case sum
    case weightedMean
    case reductionMean
    case zeroWeightMean

    public var bnnsLossReductionFunction: BNNSLossReductionFunction {
      let number: Int
      switch self {
      case .none: number = 0
      case .sum: number = 1
      case .weightedMean: number = 2
      case .reductionMean: number = 3
      case .zeroWeightMean: number = 4
      }
      return foreignValue(number, as: BNNSLossReductionFunction.self)
    }

    func divisor(_ weights: [Double]) -> Double {
      let result: Double
      switch self {
      case .none, .sum: return 1
      case .weightedMean: result = weights.reduce(0, +)
      case .reductionMean: result = Double(weights.count)
      case .zeroWeightMean: result = Double(weights.filter { $0 != 0 }.count)
      }
      return result == 0 ? 1 : result
    }
  }

  static func huberLoss(_ difference: Double, _ delta: Double) -> (loss: Double, slope: Double) {
    if Swift.abs(difference) <= delta { return (0.5 * difference * difference, difference) }
    return (delta * (Swift.abs(difference) - 0.5 * delta), difference > 0 ? delta : -delta)
  }

  // Overlap of two boxes given by their middles and sizes.
  private static func overlap(_ first: [Double], _ second: [Double]) -> Double {
    let width = Swift.min(first[0] + first[2] / 2, second[0] + second[2] / 2)
      - Swift.max(first[0] - first[2] / 2, second[0] - second[2] / 2)
    let height = Swift.min(first[1] + first[3] / 2, second[1] + second[3] / 2)
      - Swift.max(first[1] - first[3] / 2, second[1] - second[3] / 2)
    let shared = Swift.max(width, 0) * Swift.max(height, 0)
    let total = first[2] * first[3] + second[2] * second[3] - shared
    return total > 0 ? shared / total : 0
  }

  // The loss of one box guess: place, size, whether something is there, then the classes.
  private static func boxLoss(
    _ guess: [Double], _ target: [Double], anchor: (Double, Double), _ parameters: LossFunction.YoloParameters
  ) -> Double {
    let logistic = { (x: Double) in 1 / (1 + Swift._exp(-x)) }
    let x = logistic(guess[0])
    let y = logistic(guess[1])
    let width = anchor.0 * Swift._exp(Swift.min(guess[2], 30))
    let height = anchor.1 * Swift._exp(Swift.min(guess[3], 30))
    let present = logistic(guess[4])
    let fit = overlap([x, y, width, height], Array(target[0 ..< 4]))
    let delta = Double(parameters.huberDelta)
    guard target[4] > 0 else {
      if fit > Double(parameters.noObjectMaximumIoU) { return 0 }
      return Double(parameters.noObjectScale) * huberLoss(present, delta).loss
    }
    var total = Double(parameters.xyScale) * (huberLoss(x - target[0], delta).loss
      + huberLoss(y - target[1], delta).loss)
    total += Double(parameters.whScale) * (huberLoss(width - target[2], delta).loss
      + huberLoss(height - target[3], delta).loss)
    let wanted = parameters.rescore ? fit : 1
    total += Double(parameters.objectScale) * huberLoss(present - wanted, delta).loss
    let classes = LossFunction.softmaxCrossEntropy(labelSmoothing: 0)
    total += Double(parameters.classificationScale)
      * classes.measure(Array(guess.dropFirst(5)), Array(target.dropFirst(5))).losses[0]
    return total
  }

  // One loss per box, with slopes found by small steps because each box stands alone.
  private static func boxMeasure(
    _ values: [Double], _ targets: [Double], _ parameters: LossFunction.YoloParameters
  ) -> (losses: [Double], slopes: [Double]) {
    let size = Swift.max(parameters.anchorBoxSize, 5)
    let cells = Swift.max(parameters.gridColumnCount * parameters.gridRowsCount, 1)
    let anchors = Swift.max(parameters.anchorBoxCount, 1)
    var losses: [Double] = []
    var slopes = values.map { _ in 0.0 }
    for anchor in 0 ..< anchors {
      let shape = (Double(parameters.anchorsData[2 * anchor]), Double(parameters.anchorsData[2 * anchor + 1]))
      for cell in 0 ..< cells {
        let places = (0 ..< size).map { cell + cells * ($0 + size * anchor) }
        guard places.allSatisfy({ $0 < values.count && $0 < targets.count }) else { continue }
        var guess = places.map { values[$0] }
        let target = places.map { targets[$0] }
        losses.append(boxLoss(guess, target, anchor: shape, parameters))
        for (index, place) in places.enumerated() {
          let step = 1e-6
          let middle = guess[index]
          guess[index] = middle + step
          let above = boxLoss(guess, target, anchor: shape, parameters)
          guess[index] = middle - step
          let below = boxLoss(guess, target, anchor: shape, parameters)
          guess[index] = middle
          slopes[place] = (above - below) / (2 * step)
        }
      }
    }
    return (losses, slopes)
  }

  public class LossLayer: BNNS.Layer {
    private let function: BNNS.LossFunction
    private let reduction: BNNS.LossReduction

    public convenience init?(
      input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor, lossFunction: BNNS.LossFunction,
      lossReduction: BNNS.LossReduction, filterParameters: BNNSFilterParameters? = nil
    ) {
      guard input.sampleCount > 0, output.sampleCount > 0 else { return nil }
      self.init(lossFunction, lossReduction)
    }

    init(_ function: BNNS.LossFunction, _ reduction: BNNS.LossReduction) {
      self.function = function
      self.reduction = reduction
      super.init()
    }

    public func apply(
      batchSize: Int, input: BNNSNDArrayDescriptor, labels: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      generatingInputGradient inputGradient: BNNSNDArrayDescriptor
    ) throws {
      try measure(
        batchSize: batchSize, input: input, labels: labels, output: output, weights: nil,
        broadcastsWeights: false, inputGradient: inputGradient)
    }

    // The positions of one sample that form one group: all classes together, or one value each.
    private func classGroups(_ input: BNNSNDArrayDescriptor) -> [[Int]] {
      let dimensions = input.dimensions
      let axis = input.shape.parts.layout.number == 0x30000 ? 2 : 0
      if function.coversClasses { return groups(of: dimensions, along: [axis]) }
      return [Array(0 ..< input.sampleCount)]
    }

    func measure(
      batchSize: Int, input: BNNSNDArrayDescriptor, labels: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      weights: BNNSNDArrayDescriptor?, broadcastsWeights: Bool, inputGradient: BNNSNDArrayDescriptor
    ) throws {
      guard input.data != nil, labels.data != nil, output.data != nil else {
        throw BNNS.Error.arrayDescriptorInvalidData
      }
      let values = input.values(samples: batchSize)
      let targets = labels.values(samples: batchSize)
      let size = input.sampleCount
      let targetSize = labels.sampleCount
      let parts = classGroups(input)
      var losses: [Double] = []
      var slopes: [Double] = []
      var owners: [[Int]] = []
      for sample in 0 ..< batchSize {
        let guesses = Array(values[sample * size ..< (sample + 1) * size])
        let wanted = Array(targets[sample * targetSize ..< (sample + 1) * targetSize])
        var change = guesses.map { _ in 0.0 }
        if case .yolo(let parameters) = function {
          let result = BNNS.boxMeasure(guesses, wanted, parameters)
          losses += result.losses
          change = result.slopes
          let block = Swift.max(parameters.anchorBoxSize, 5)
          let cells = Swift.max(parameters.gridColumnCount * parameters.gridRowsCount, 1)
          for box in result.losses.indices {
            owners.append((0 ..< block).map { sample * size + box % cells + cells * ($0 + block * (box / cells)) })
          }
        } else {
          for (number, part) in parts.enumerated() {
            let target: [Double]
            // Fewer labels than predictions name the right class of each group.
            if function.coversClasses && targetSize == parts.count && size != targetSize {
              target = part.indices.map { Double($0) == wanted[number] ? 1 : 0 }
            } else {
              target = part.map { wanted[$0 % wanted.count] }
            }
            let result = function.measure(part.map { guesses[$0] }, target)
            for (index, place) in part.enumerated() { change[place] = result.slopes[index] }
            losses += result.losses
            if function.coversClasses {
              owners.append(part.map { sample * size + $0 })
            } else {
              owners += part.map { [sample * size + $0] }
            }
          }
        }
        slopes += change
      }
      let factors = factors(weights, count: losses.count, batch: batchSize, broadcasts: broadcastsWeights)
      let divisor = reduction.divisor(factors)
      let weighted = zip(losses, factors).map { $0 * $1 }
      if reduction == .none {
        output.setValues(weighted, samples: batchSize)
      } else {
        output.setValues([weighted.reduce(0, +) / divisor])
      }
      for (number, places) in owners.enumerated() {
        for place in places { slopes[place] *= factors[number] / divisor }
      }
      inputGradient.setValues(slopes, samples: batchSize)
    }

    private func factors(
      _ weights: BNNSNDArrayDescriptor?, count: Int, batch: Int, broadcasts: Bool
    ) -> [Double] {
      guard let weights = weights, weights.data != nil else { return [Double](repeating: 1, count: count) }
      let stored = weights.values(samples: broadcasts ? 1 : batch)
      if stored.isEmpty { return [Double](repeating: 1, count: count) }
      return (0 ..< count).map { stored[$0 % stored.count] }
    }
  }
}

extension BNNS.LossLayer {
  public func apply(
    batchSize: Int, input: BNNSNDArrayDescriptor, labels: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
    weights: BNNSNDArrayDescriptor?, broadcastsWeights: Bool,
    generatingInputGradient inputGradient: BNNSNDArrayDescriptor
  ) throws {
    try measure(
      batchSize: batchSize, input: input, labels: labels, output: output, weights: weights,
      broadcastsWeights: broadcastsWeights, inputGradient: inputGradient)
  }
}
