// Arithmetic on every element of one, two or three arrays, repeating short dimensions
//
// Used by games that combine arrays as part of a network.
// Uses the layer base class, activation functions and array descriptors.
//
// Main parts, in order: argument kinds, the functions, the shared walk, unary, binary and ternary layers.

import Foundation

extension BNNS {
  public enum DescriptorType {
    case constant
    case sample
    case parameter
  }

  public enum ArithmeticUnaryFunction: CaseIterable {
    case squareRoot
    case reciprocalSquareRoot
    case floor
    case ceil
    case round
    case sin
    case cos
    case tan
    case asin
    case acos
    case atan
    case sinh
    case cosh
    case tanh
    case asinh
    case acosh
    case atanh
    case exp
    case exp2
    case log
    case log2
    case abs
    case sign
    case negate
    case reciprocal
    case square
    case erf

    func value(_ x: Double) -> Double {
      switch self {
      case .squareRoot: return x.squareRoot()
      case .reciprocalSquareRoot: return 1 / x.squareRoot()
      case .floor: return Foundation.floor(x)
      case .ceil: return Foundation.ceil(x)
      case .round: return x.rounded()
      case .sin: return Swift._sin(x)
      case .cos: return Swift._cos(x)
      case .tan: return Foundation.tan(x)
      case .asin: return Foundation.asin(x)
      case .acos: return Foundation.acos(x)
      case .atan: return Foundation.atan(x)
      case .sinh: return Foundation.sinh(x)
      case .cosh: return Foundation.cosh(x)
      case .tanh: return Foundation.tanh(x)
      case .asinh: return Foundation.asinh(x)
      case .acosh: return Foundation.acosh(x)
      case .atanh: return Foundation.atanh(x)
      case .exp: return Swift._exp(x)
      case .exp2: return Swift._exp2(x)
      case .log: return Swift._log(x)
      case .log2: return Swift._log2(x)
      case .abs: return Swift.abs(x)
      case .sign: return x > 0 ? 1 : (x < 0 ? -1 : 0)
      case .negate: return -x
      case .reciprocal: return 1 / x
      case .square: return x * x
      case .erf: return Foundation.erf(x)
      }
    }

    public var bnnsArithmeticFunction: BNNSArithmeticFunction {
      return foreignValue(0 + ArithmeticUnaryFunction.allCases.firstIndex(of: self)!, as: BNNSArithmeticFunction.self)
    }
  }

  public enum ArithmeticBinaryFunction: CaseIterable {
    case add
    case subtract
    case multiply
    case multiplyNoNaN
    case divide
    case divideNoNaN
    case pow
    case max
    case min
    case flooringDivide
    case truncatingDivide
    case truncatingRemainder

    func value(_ x: Double, _ y: Double) -> Double {
      switch self {
      case .add: return x + y
      case .subtract: return x - y
      case .multiply: return x * y
      case .multiplyNoNaN: return y == 0 ? 0 : x * y
      case .divide: return x / y
      case .divideNoNaN: return y == 0 ? 0 : x / y
      case .pow: return Foundation.pow(x, y)
      case .max: return Swift.max(x, y)
      case .min: return Swift.min(x, y)
      case .flooringDivide: return Foundation.floor(x / y)
      case .truncatingDivide: return Foundation.trunc(x / y)
      case .truncatingRemainder: return x.truncatingRemainder(dividingBy: y)
      }
    }

    public var bnnsArithmeticFunction: BNNSArithmeticFunction {
      return foreignValue(100 + ArithmeticBinaryFunction.allCases.firstIndex(of: self)!,
          as: BNNSArithmeticFunction.self)
    }
  }

  public enum ArithmeticTernaryFunction {
    case multiplyAdd

    func value(_ x: Double, _ y: Double, _ z: Double) -> Double { return x * y + z }

    public var bnnsArithmeticFunction: BNNSArithmeticFunction {
      return foreignValue(200, as: BNNSArithmeticFunction.self)
    }
  }
}

// One argument of an elementwise operation, spread over the output's shape.
struct ArithmeticArgument {
  let type: BNNS.DescriptorType
  let dimensions: [Int]
  let map: [Int]

  init(_ descriptor: BNNSNDArrayDescriptor, _ type: BNNS.DescriptorType, output: [Int]) {
    self.type = type
    dimensions = descriptor.dimensions
    map = broadcastMap(from: descriptor.dimensions, to: output)
  }

  // Only sample arguments carry a different value for every member of the batch.
  func values(_ descriptor: BNNSNDArrayDescriptor, batch: Int) -> [[Double]] {
    let size = product(dimensions)
    if type != .sample { return [[Double]](repeating: descriptor.values(), count: batch) }
    let all = descriptor.values(samples: batch)
    return (0 ..< batch).map { Array(all[$0 * size ..< ($0 + 1) * size]) }
  }

  func store(_ wide: [[Double]], into descriptor: BNNSNDArrayDescriptor, output: [Int]) {
    let narrow = wide.map { gathered($0, from: output, to: dimensions) }
    if type == .sample {
      descriptor.setValues(narrow.flatMap { $0 }, samples: narrow.count)
    } else if let first = narrow.first {
      descriptor.setValues(narrow.dropFirst().reduce(first) { zip($0, $1).map(+) })
    }
  }
}

// Applies a function of several arguments to every position of every batch member.
struct ArithmeticWalk {
  let arguments: [ArithmeticArgument]
  let output: [Int]
  let activation: BNNS.ActivationFunction
  let function: ([Double]) -> Double

  private func inputs(_ descriptors: [BNNSNDArrayDescriptor], batch: Int) -> [[[Double]]] {
    return zip(arguments, descriptors).map { $0.0.values($0.1, batch: batch) }
  }

  private func plain(_ values: [[[Double]]], sample: Int) -> [Double] {
    var given = [Double](repeating: 0, count: arguments.count)
    return (0 ..< product(output)).map { index in
      for (number, argument) in arguments.enumerated() { given[number] = values[number][sample][argument.map[index]] }
      return function(given)
    }
  }

  func forward(_ descriptors: [BNNSNDArrayDescriptor], into result: BNNSNDArrayDescriptor, batch: Int) {
    let values = inputs(descriptors, batch: batch)
    let all = (0 ..< batch).flatMap { activation.apply(plain(values, sample: $0)) }
    result.setValues(all, samples: batch)
  }

  func backward(
    _ descriptors: [BNNSNDArrayDescriptor], change: BNNSNDArrayDescriptor,
    into gradients: [BNNSNDArrayDescriptor], batch: Int
  ) {
    let values = inputs(descriptors, batch: batch)
    let changes = change.values(samples: batch)
    let size = product(output)
    var results = [[[Double]]](repeating: [], count: arguments.count)
    for sample in 0 ..< batch {
      let slope = activation.gradient(
        plain(values, sample: sample), Array(changes[sample * size ..< (sample + 1) * size]))
      var parts = [[Double]](repeating: [Double](repeating: 0, count: size), count: arguments.count)
      var given = [Double](repeating: 0, count: arguments.count)
      for index in 0 ..< size {
        for (number, argument) in arguments.enumerated() {
          given[number] = values[number][sample][argument.map[index]]
        }
        for number in arguments.indices {
          let step = 1e-6
          var higher = given
          var lower = given
          higher[number] += step
          lower[number] -= step
          parts[number][index] = (function(higher) - function(lower)) / (2 * step) * slope[index]
        }
      }
      for number in arguments.indices { results[number].append(parts[number]) }
    }
    for (number, argument) in arguments.enumerated() {
      argument.store(results[number], into: gradients[number], output: output)
    }
  }
}

extension BNNS {
  public class UnaryArithmeticLayer: BNNS.Layer {
    private let walk: ArithmeticWalk

    public convenience init?(
      input: BNNSNDArrayDescriptor, inputDescriptorType: BNNS.DescriptorType, output: BNNSNDArrayDescriptor,
      outputDescriptorType: BNNS.DescriptorType, function: BNNS.ArithmeticUnaryFunction,
      activation: BNNS.ActivationFunction = .identity, filterParameters: BNNSFilterParameters? = nil
    ) {
      let shape = output.dimensions
      self.init(walk: ArithmeticWalk(
        arguments: [ArithmeticArgument(input, inputDescriptorType, output: shape)], output: shape,
        activation: activation, function: { function.value($0[0]) }))
    }

    init(walk: ArithmeticWalk) {
      self.walk = walk
      super.init()
    }

    public func apply(batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor) throws {
      walk.forward([input], into: output, batch: batchSize)
    }

    public func applyBackward(
      batchSize: Int, input: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      outputGradient: BNNSNDArrayDescriptor, generatingInputGradient inputGradient: BNNSNDArrayDescriptor
    ) throws {
      walk.backward([input], change: outputGradient, into: [inputGradient], batch: batchSize)
    }
  }

  public class BinaryArithmeticLayer: BNNS.Layer {
    private let walk: ArithmeticWalk

    public convenience init?(
      inputA: BNNSNDArrayDescriptor, inputADescriptorType: BNNS.DescriptorType, inputB: BNNSNDArrayDescriptor,
      inputBDescriptorType: BNNS.DescriptorType, output: BNNSNDArrayDescriptor,
      outputDescriptorType: BNNS.DescriptorType, function: BNNS.ArithmeticBinaryFunction,
      activation: BNNS.ActivationFunction = .identity, filterParameters: BNNSFilterParameters? = nil
    ) {
      let shape = output.dimensions
      self.init(walk: ArithmeticWalk(
        arguments: [
          ArithmeticArgument(inputA, inputADescriptorType, output: shape),
          ArithmeticArgument(inputB, inputBDescriptorType, output: shape)
        ],
        output: shape, activation: activation, function: { function.value($0[0], $0[1]) }))
    }

    init(walk: ArithmeticWalk) {
      self.walk = walk
      super.init()
    }

    public func apply(
      batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor
    ) throws {
      walk.forward([inputA, inputB], into: output, batch: batchSize)
    }

    public func applyBackward(
      batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, output: BNNSNDArrayDescriptor,
      outputGradient: BNNSNDArrayDescriptor, generatingInputAGradient inputAGradient: BNNSNDArrayDescriptor,
      generatingInputBGradient inputBGradient: BNNSNDArrayDescriptor
    ) throws {
      walk.backward(
        [inputA, inputB], change: outputGradient, into: [inputAGradient, inputBGradient], batch: batchSize)
    }
  }

  public class TernaryArithmeticLayer: BNNS.Layer {
    private let walk: ArithmeticWalk

    public convenience init?(
      inputA: BNNSNDArrayDescriptor, inputADescriptorType: BNNS.DescriptorType, inputB: BNNSNDArrayDescriptor,
      inputBDescriptorType: BNNS.DescriptorType, inputC: BNNSNDArrayDescriptor,
      inputCDescriptorType: BNNS.DescriptorType, output: BNNSNDArrayDescriptor,
      outputDescriptorType: BNNS.DescriptorType, function: BNNS.ArithmeticTernaryFunction,
      activation: BNNS.ActivationFunction = .identity, filterParameters: BNNSFilterParameters? = nil
    ) {
      let shape = output.dimensions
      self.init(walk: ArithmeticWalk(
        arguments: [
          ArithmeticArgument(inputA, inputADescriptorType, output: shape),
          ArithmeticArgument(inputB, inputBDescriptorType, output: shape),
          ArithmeticArgument(inputC, inputCDescriptorType, output: shape)
        ],
        output: shape, activation: activation, function: { function.value($0[0], $0[1], $0[2]) }))
    }

    init(walk: ArithmeticWalk) {
      self.walk = walk
      super.init()
    }

    public func apply(
      batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, inputC: BNNSNDArrayDescriptor,
      output: BNNSNDArrayDescriptor
    ) throws {
      walk.forward([inputA, inputB, inputC], into: output, batch: batchSize)
    }

    public func applyBackward(
      batchSize: Int, inputA: BNNSNDArrayDescriptor, inputB: BNNSNDArrayDescriptor, inputC: BNNSNDArrayDescriptor,
      output: BNNSNDArrayDescriptor, outputGradient: BNNSNDArrayDescriptor,
      generatingInputAGradient inputAGradient: BNNSNDArrayDescriptor,
      generatingInputBGradient inputBGradient: BNNSNDArrayDescriptor,
      generatingInputCGradient inputCGradient: BNNSNDArrayDescriptor
    ) throws {
      walk.backward(
        [inputA, inputB, inputC], change: outputGradient,
        into: [inputAGradient, inputBGradient, inputCGradient], batch: batchSize)
    }
  }
}
