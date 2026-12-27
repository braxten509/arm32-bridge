// The graph builder: tensors that remember how they are computed, arguments, constants and choices.
//
// Used by games that build graphs in Swift, and by the reader of compiled model files.
// Uses the graph values.
//
// Main parts, in order: the node, the builder and tensor, arguments and constants, parameters, slicing, choices.

final class GraphNode {
  enum Role {
    case argument(shares: Bool)
    case constant
    case operation
  }

  let role: Role
  let type: BNNSDataType
  let inputs: [GraphNode]
  var name: String?
  // For a slice written into an argument: the argument the result goes back to.
  var origin: GraphNode?
  // The known shape, with -1 for lengths given only when the graph runs.
  var shape: [Int]?
  let compute: ([GraphValue]) throws -> GraphValue

  init(
    _ role: Role, type: BNNSDataType, inputs: [GraphNode] = [], name: String? = nil, shape: [Int]? = nil,
    compute: @escaping ([GraphValue]) throws -> GraphValue
  ) {
    self.role = role
    self.type = type
    self.inputs = inputs
    self.name = name
    self.shape = shape
    self.compute = compute
  }
}

protocol GraphNodeHolder {
  var graphNode: GraphNode { get }
}

extension BNNSGraph {
  public struct Builder {
    final class Record {
      var arguments: [GraphNode] = []
    }

    let record = Record()

    public struct Tensor<T: BNNSScalar>: BNNSGraph.TensorDescriptor, CustomStringConvertible, GraphNodeHolder {
      var node: GraphNode
      let builder: BNNSGraph.Builder

      var graphNode: GraphNode { return node }

      init(_ node: GraphNode, _ builder: BNNSGraph.Builder) {
        self.node = node
        self.builder = builder
      }

      public var tensorData: UnsafeMutableRawPointer? { return nil }
      public var dataType: BNNSDataType? { return node.type }
      public var rank: Int? { return node.shape?.count }
      public var shape: [Int]? { return node.shape }

      public var stride: [Int]? {
        guard let shape = node.shape, !shape.contains(where: { $0 < 0 }) else { return nil }
        return packedSteps(shape.reversed()).reversed()
      }

      public var description: String {
        let lengths = node.shape.map { $0.map(String.init).joined(separator: " x ") } ?? "unknown shape"
        return "\(node.name ?? "tensor"): \(T.self), \(lengths)"
      }
    }

    public enum Intent {
      case input
      case inputOutput
    }

    public func argument<T: BNNSScalar>(
      name: String? = nil, dataType: T.Type, shape: [Int], intent: BNNSGraph.Builder.Intent = .input
    ) -> BNNSGraph.Builder.Tensor<T> {
      let node = GraphNode(
        .argument(shares: intent == .inputOutput), type: T.bnnsDataType,
        name: name ?? "input_\(record.arguments.count)", shape: shape
      ) { _ in throw BNNSGraph.Error.unableToExecute }
      record.arguments.append(node)
      return Tensor(node, self)
    }

    func stored<T: BNNSScalar>(_ value: GraphValue, name: String?) -> BNNSGraph.Builder.Tensor<T> {
      let node = GraphNode(.constant, type: T.bnnsDataType, name: name, shape: value.shape) { _ in value }
      return Tensor(node, self)
    }

    public func constant<T: BNNSScalar>(name: String? = nil, value: T) -> BNNSGraph.Builder.Tensor<T> {
      return stored(GraphValue([], doubles([value])), name: name)
    }

    public func constant<T: BNNSScalar>(
      name: String? = nil, values: some AccelerateBuffer<T>, shape: [Int]? = nil
    ) -> BNNSGraph.Builder.Tensor<T> {
      let numbers = values.withUnsafeBufferPointer { doubles(Array($0)) }
      return stored(GraphValue(shape ?? [numbers.count], numbers), name: name)
    }

    public protocol OperationParameter<Element> {
      associatedtype Element: BNNSScalar
      func graphBuilderTensor(_ builder: BNNSGraph.Builder) -> BNNSGraph.Builder.Tensor<Element>
    }

    public protocol SliceIndex {}

    public struct SliceRange: BNNSGraph.Builder.SliceIndex, Equatable, Sendable {
      public let startIndex: Int
      public let endIndex: Int
      public static let fillAll = SliceRange(startIndex: 0, endIndex: Int.max)

      public init(startIndex: Int = 0, endIndex: Int) {
        self.startIndex = startIndex
        self.endIndex = endIndex
      }
    }

    public enum ScatterMode: Hashable, Sendable {
      case update
      case add
      case subtract
      case multiply
      case divide
      case maximum
      case minimum
    }

    public enum Direction: Hashable, Sendable {
      case forward
      case reverse
    }

    public enum Activation: Hashable, Sendable {
      case hardSigmoid
      case linear
      case relu
      case scaledTanh
      case sigmoid
      case tanh
    }

    public enum SortOrder: Hashable, Sendable {
      case ascending
      case descending
    }

    public enum PoolingFunction: Hashable, Sendable {
      case average(includePadding: Bool)
      case l2Norm
      case max
    }

    public enum CeilingMode: Hashable, Sendable {
      case floor
      case ceiling
    }

    public enum Padding: Hashable, Sendable {
      case constant(value: Float)
      case reflection
      case replication
    }

    public enum ConvolutionPadding: Hashable, Sendable {
      case valid
      case custom(padding: [Int])
      case same
      case lower
    }

    public typealias PoolingPadding = BNNSGraph.Builder.ConvolutionPadding
  }
}

// Plain numbers of any graph element type as doubles.
func doubles<T: BNNSScalar>(_ values: [T]) -> [Double] {
  return values.withUnsafeBytes { bytes in
    guard let start = bytes.baseAddress else { return [] }
    return (0 ..< values.count).map { loadValue(start, at: $0, type: T.bnnsDataType) }
  }
}

extension BNNSGraph.Builder.Tensor: BNNSGraph.Builder.OperationParameter {
  public typealias Element = T

  public func graphBuilderTensor(_ builder: BNNSGraph.Builder) -> BNNSGraph.Builder.Tensor<T> {
    return self
  }
}

extension Array: BNNSGraph.Builder.OperationParameter where Element: BNNSScalar {
  public func graphBuilderTensor(_ builder: BNNSGraph.Builder) -> BNNSGraph.Builder.Tensor<Element> {
    return builder.constant(values: self)
  }
}

extension ContiguousArray: BNNSGraph.Builder.OperationParameter where Element: BNNSScalar {
  public func graphBuilderTensor(_ builder: BNNSGraph.Builder) -> BNNSGraph.Builder.Tensor<Element> {
    return builder.constant(values: self)
  }
}

extension ArraySlice: BNNSGraph.Builder.OperationParameter where Element: BNNSScalar {
  public func graphBuilderTensor(_ builder: BNNSGraph.Builder) -> BNNSGraph.Builder.Tensor<Element> {
    return builder.constant(values: Array(self))
  }
}

extension UnsafeBufferPointer: BNNSGraph.Builder.OperationParameter where Element: BNNSScalar {
  public func graphBuilderTensor(_ builder: BNNSGraph.Builder) -> BNNSGraph.Builder.Tensor<Element> {
    return builder.constant(values: Array(self))
  }
}

extension UnsafeMutableBufferPointer: BNNSGraph.Builder.OperationParameter where Element: BNNSScalar {
  public func graphBuilderTensor(_ builder: BNNSGraph.Builder) -> BNNSGraph.Builder.Tensor<Element> {
    return builder.constant(values: Array(self))
  }
}

extension Float16: BNNSGraph.Builder.OperationParameter {
  public typealias Element = Float16

  public func graphBuilderTensor(_ builder: BNNSGraph.Builder) -> BNNSGraph.Builder.Tensor<Float16> {
    return builder.constant(value: self)
  }
}

extension Float: BNNSGraph.Builder.OperationParameter {
  public typealias Element = Float

  public func graphBuilderTensor(_ builder: BNNSGraph.Builder) -> BNNSGraph.Builder.Tensor<Float> {
    return builder.constant(value: self)
  }
}

extension BNNSGraph.Builder {
  private func matrix<T: BNNSScalar>(_ lines: [[T]], rowMajor: Bool) -> Tensor<T> {
    let width = lines.first?.count ?? 0
    precondition(lines.allSatisfy { $0.count == width }, "All inner arrays must have the same length.")
    let numbers = lines.map { doubles($0) }
    // Inner arrays are rows when row major, columns otherwise.
    let shape = rowMajor ? [lines.count, width] : [width, lines.count]
    return stored(GraphValue(shape: shape) { place in
      rowMajor ? numbers[place[0]][place[1]] : numbers[place[1]][place[0]]
    }, name: nil)
  }

  public func constant(values: [[Float16]], rowMajor: Bool = false) -> BNNSGraph.Builder.Tensor<Float16> {
    return matrix(values, rowMajor: rowMajor)
  }

  public func constant(values: [[Float]], rowMajor: Bool = false) -> BNNSGraph.Builder.Tensor<Float> {
    return matrix(values, rowMajor: rowMajor)
  }
}

extension Range: BNNSGraph.Builder.SliceIndex where Bound == Int {}
extension ClosedRange: BNNSGraph.Builder.SliceIndex where Bound == Int {}
extension PartialRangeFrom: BNNSGraph.Builder.SliceIndex where Bound == Int {}
extension PartialRangeThrough: BNNSGraph.Builder.SliceIndex where Bound == Int {}
extension PartialRangeUpTo: BNNSGraph.Builder.SliceIndex where Bound == Int {}
extension Int: BNNSGraph.Builder.SliceIndex {}

// The positions one index picks on an axis of the given length, and whether the axis goes away.
private func positions(_ index: BNNSGraph.Builder.SliceIndex?, length: Int) -> (places: [Int], drops: Bool) {
  func wrapped(_ place: Int) -> Int { return place < 0 ? place + length : place }
  func span(_ low: Int, _ high: Int) -> [Int] {
    let start = min(max(wrapped(low), 0), length)
    let end = min(max(wrapped(high), start), length)
    return Array(start ..< end)
  }
  let past = { (place: Int) -> Int in place == -1 || place == Int.max ? length : place + 1 }
  switch index {
  case let single as Int: return ([wrapped(single)], true)
  case let range as Range<Int>: return (span(range.lowerBound, range.upperBound), false)
  case let range as ClosedRange<Int>: return (span(range.lowerBound, past(range.upperBound)), false)
  case let range as PartialRangeFrom<Int>: return (span(range.lowerBound, length), false)
  case let range as PartialRangeThrough<Int>: return (span(0, past(range.upperBound)), false)
  case let range as PartialRangeUpTo<Int>: return (span(0, range.upperBound), false)
  case let range as BNNSGraph.Builder.SliceRange: return (span(range.startIndex, range.endIndex), false)
  default: return (Array(0 ..< length), false)
  }
}

private func sliceAxes(_ ranges: [BNNSGraph.Builder.SliceIndex], _ shape: [Int]) -> [(places: [Int], drops: Bool)] {
  return shape.indices.map { axis in
    positions(axis < ranges.count ? ranges[axis] : nil, length: shape[axis])
  }
}

extension BNNSGraph.Builder.Tensor {
  public subscript(ranges: any BNNSGraph.Builder.SliceIndex...) -> BNNSGraph.Builder.Tensor<T> {
    get {
      return apply { value in
        let axes = sliceAxes(ranges, value.shape)
        let shape = axes.filter { !$0.drops }.map { $0.places.count }
        var place = [Int](repeating: 0, count: axes.count)
        return GraphValue(shape: shape) { at in
          var next = 0
          for (axis, part) in axes.enumerated() {
            place[axis] = part.drops ? part.places[0] : part.places[at[next]]
            if !part.drops { next += 1 }
          }
          return value[place]
        }
      }
    }
    set {
      let written = apply(newValue) { old, new in
        let axes = sliceAxes(ranges, old.shape)
        let shape = axes.map { $0.places.count }
        var result = old
        let source = spread(new, to: axes.filter { !$0.drops }.map { $0.places.count })
        for index in 0 ..< shape.reduce(1, *) {
          let at = rowPlace(index, shape)
          let place = axes.indices.map { axes[$0].places[at[$0]] }
          result.values[rowOffset(place, old.shape)] = source[index]
        }
        return result
      }
      written.node.origin = node.origin ?? node
      node = written.node
    }
  }
}
