// Compiled graphs: compiling from Swift or a model folder, and running them on tensors or pointers.
//
// Used by games that run machine learned models.
// Uses the graph builder, the model file reader and the tensor helpers.
//
// Main parts, in order: the namespace and its settings, the compiled form, the context, running.

public enum BNNSGraph {
  public protocol PointerArgument {
    associatedtype Element
    var baseAddress: UnsafeMutablePointer<Element>? { get }
    var count: Int { get }
  }

  public protocol TensorDescriptor {
    var tensorData: UnsafeMutableRawPointer? { get }
  }

  public struct CompileOptions {
    public struct OptimizationPreference: Equatable {
      @usableFromInline internal var value: BNNSGraphOptimizationPreference

      @usableFromInline @inline(__always) internal init(_ value: BNNSGraphOptimizationPreference) {
        self.value = value
      }

      @inlinable public static var performance: BNNSGraph.CompileOptions.OptimizationPreference {
        return Self(BNNSGraphOptimizationPreferencePerformance)
      }

      @inlinable public static var internalRepresentationSize: BNNSGraph.CompileOptions.OptimizationPreference {
        return Self(BNNSGraphOptimizationPreferenceIRSize)
      }

      public static func == (
        a: BNNSGraph.CompileOptions.OptimizationPreference, b: BNNSGraph.CompileOptions.OptimizationPreference
      ) -> Bool {
        return withUnsafeBytes(of: a.value) { first in
          withUnsafeBytes(of: b.value) { second in first.elementsEqual(second) }
        }
      }
    }

    public var useSingleThread: Bool
    public var generateDebugInfo: Bool
    public var optimizationPreference: BNNSGraph.CompileOptions.OptimizationPreference

    public init() {
      self.init(useSingleThread: false)
    }

    public init(
      useSingleThread: Bool = false, generateDebugInfo: Bool = false,
      optimizationPreference: BNNSGraph.CompileOptions.OptimizationPreference = .performance
    ) {
      self.useSingleThread = useSingleThread
      self.generateDebugInfo = generateDebugInfo
      self.optimizationPreference = optimizationPreference
    }
  }

  public struct Shape: ExpressibleByArrayLiteral {
    public typealias ArrayLiteralElement = Int

    public var dimensions: [Int]

    public init(arrayLiteral elements: Int...) {
      dimensions = elements
    }

    public init(_ shape: [Int]) {
      dimensions = shape
    }
  }

  public enum Error: Swift.Error {
    case unableToCreateGraph
    case unableToCreateContext
    case unableToExecute
    case unableToSetDynamicShapes
    case unableToMakeGraph(_: String)
  }

  public static func makeContext(
    options: BNNSGraph.CompileOptions = CompileOptions(),
    _ block: (inout BNNSGraph.Builder) -> [any BNNSGraph.TensorDescriptor]
  ) throws -> BNNSGraph.Context {
    var builder = BNNSGraph.Builder()
    let results = block(&builder)
    let outputs = results.compactMap { ($0 as? GraphNodeHolder)?.graphNode }
    guard !outputs.isEmpty else { throw BNNSGraph.Error.unableToMakeGraph("The graph has no outputs.") }
    for (number, node) in outputs.enumerated() where node.name == nil { node.name = "output_\(number)" }
    let graph = CompiledGraph(name: "main", inputs: builder.record.arguments, outputs: outputs)
    return BNNSGraph.Context(graphs: [graph])
  }

  public class Context {
    private var graphs: [CompiledGraph]
    public var checkForNaNsAndInfinities = false

    init(graphs: [CompiledGraph]) {
      self.graphs = graphs
    }

    private init(path: String, functionName: String?, loading: Void) throws {
      graphs = try ModelFile(path: path).graphs()
      if let name = functionName {
        graphs = graphs.filter { $0.name == name }
      }
      guard !graphs.isEmpty else { throw BNNSGraph.Error.unableToCreateGraph }
    }

    public convenience init(
      compileFromPath path: String, functionName: String? = nil,
      options: BNNSGraph.CompileOptions = CompileOptions()
    ) throws {
      try self.init(path: path, functionName: functionName, loading: ())
    }

    public convenience init(
      compileFromPath path: String, functionName: String? = nil,
      options: BNNSGraph.CompileOptions = CompileOptions()
    ) async throws {
      try self.init(path: path, functionName: functionName, loading: ())
    }

    private func graph(_ function: String?) -> CompiledGraph? {
      guard let name = function else { return graphs.first }
      return graphs.first { $0.name == name }
    }

    public var functionCount: Int { return graphs.count }
    public var functionNames: [String] { return graphs.map { $0.name } }
    public var streamingAdvanceCount: Int { return 1 }

    public func argumentCount(forFunction function: String? = nil) -> Int {
      return graph(function)?.arguments.count ?? 0
    }

    public func argumentNames(forFunction function: String? = nil) -> [String] {
      return graph(function)?.arguments.map { $0.name ?? "" } ?? []
    }

    public func argumentPosition(forFunction function: String? = nil, argument: String) -> Int {
      return argumentNames(forFunction: function).firstIndex(of: argument) ?? -1
    }

    public func setBatchSize(_ batchSize: Int, forFunction function: String? = nil) {
      resize(batchSize, function)
    }

    public func setBatchSize(_ batchSize: Int, forFunction function: String? = nil) async {
      resize(batchSize, function)
    }

    private func resize(_ batchSize: Int, _ function: String?) {
      for node in graph(function)?.inputs ?? [] where !(node.shape?.isEmpty ?? true) {
        node.shape?[0] = batchSize
      }
    }

    public func setDynamicShapes(
      _ shapes: [BNNSGraph.Shape], forFunction function: String? = nil
    ) async throws -> [BNNSGraph.Shape] {
      guard let found = graph(function), shapes.count == found.arguments.count else {
        throw BNNSGraph.Error.unableToSetDynamicShapes
      }
      var values: [ObjectIdentifier: GraphValue] = [:]
      for (node, shape) in zip(found.arguments, shapes) where found.inputs.contains(where: { $0 === node }) {
        guard !shape.dimensions.contains(where: { $0 < 0 }) else {
          throw BNNSGraph.Error.unableToSetDynamicShapes
        }
        node.shape = shape.dimensions
        values[ObjectIdentifier(node)] = GraphValue(zeros: shape.dimensions)
      }
      return try found.arguments.map { node in
        BNNSGraph.Shape(try found.value(of: node, &values).shape)
      }
    }

    public func tensor(
      forFunction function: String? = nil, argument: String, fillKnownDynamicShapes: Bool
    ) -> BNNSTensor? {
      guard let node = graph(function)?.arguments.first(where: { $0.name == argument }) else { return nil }
      let shape = (node.shape ?? []).map { max($0, fillKnownDynamicShapes ? -1 : 0) }
      let steps = [Int](packedSteps(shape.reversed().map { max($0, 1) }).reversed())
      return BNNSTensor(dataType: node.type, shape: shape, stride: steps)
    }

    public func allocateTensor(
      forFunction function: String? = nil, argument: String, fillKnownDynamicShapes: Bool
    ) -> BNNSTensor? {
      guard var made = tensor(forFunction: function, argument: argument, fillKnownDynamicShapes: true),
        !made.dimensions.contains(where: { $0 < 0 })
      else { return nil }
      let bytes = made.count * byteCount(of: made.data_type)
      let storage = UnsafeMutableRawPointer.allocate(byteCount: max(bytes, 1), alignment: 64)
      storage.initializeMemory(as: UInt8.self, repeating: 0, count: max(bytes, 1))
      made.data = storage
      made.data_size_in_bytes = numericCast(bytes)
      return made
    }

    public func executeFunction(_ function: String? = nil, arguments: inout [BNNSTensor]) throws {
      try run(function, tensors: &arguments)
    }

    public func executeFunction(_ function: String? = nil, arguments: inout [BNNSTensor]) async throws {
      try run(function, tensors: &arguments)
    }

    private func checked(_ value: GraphValue) throws -> GraphValue {
      if checkForNaNsAndInfinities && value.values.contains(where: { !$0.isFinite }) {
        throw BNNSGraph.Error.unableToExecute
      }
      return value
    }

    private func run(_ function: String?, tensors: inout [BNNSTensor]) throws {
      guard let found = graph(function), tensors.count == found.arguments.count else {
        throw BNNSGraph.Error.unableToExecute
      }
      var values: [ObjectIdentifier: GraphValue] = [:]
      for node in found.inputs {
        guard let position = found.position(of: node), tensors[position].data != nil else {
          throw BNNSGraph.Error.unableToExecute
        }
        let tensor = tensors[position]
        values[ObjectIdentifier(node)] = GraphValue(tensor.dimensions, tensor.values())
      }
      let results = try found.outputs.map { try checked(found.value(of: $0, &values)) }
      for (output, value) in zip(found.outputs, results) {
        guard let position = found.position(of: output), tensors[position].data != nil,
          tensors[position].count >= value.count
        else { throw BNNSGraph.Error.unableToExecute }
        tensors[position].setValues(value.values)
      }
    }

    public func executeFunction<T: BNNSGraph.PointerArgument>(
      _ function: String? = nil, arguments: [T]
    ) throws {
      guard let found = graph(function), arguments.count == found.arguments.count else {
        throw BNNSGraph.Error.unableToExecute
      }
      var values: [ObjectIdentifier: GraphValue] = [:]
      for node in found.inputs {
        guard let position = found.position(of: node), let base = arguments[position].baseAddress else {
          throw BNNSGraph.Error.unableToExecute
        }
        var shape = node.shape ?? [arguments[position].count]
        if let open = shape.firstIndex(where: { $0 < 0 }) {
          shape[open] = arguments[position].count / max(shape.filter { $0 >= 0 }.reduce(1, *), 1)
        }
        let count = shape.reduce(1, *)
        guard count <= arguments[position].count else { throw BNNSGraph.Error.unableToExecute }
        let start = UnsafeRawPointer(base)
        values[ObjectIdentifier(node)] = GraphValue(
          shape, (0 ..< count).map { loadValue(start, at: $0, type: node.type) })
      }
      let results = try found.outputs.map { try checked(found.value(of: $0, &values)) }
      for (output, value) in zip(found.outputs, results) {
        guard let position = found.position(of: output), let base = arguments[position].baseAddress,
          arguments[position].count >= value.count
        else { throw BNNSGraph.Error.unableToExecute }
        let start = UnsafeMutableRawPointer(base)
        for (index, number) in value.values.enumerated() {
          storeValue(number, to: start, at: index, type: output.type)
        }
      }
    }
  }
}

extension UnsafeMutableBufferPointer: BNNSGraph.PointerArgument where Element: BNNSScalar {}

// One function of a graph: its arguments are the outputs, then the inputs not reused as outputs.
struct CompiledGraph {
  let name: String
  let inputs: [GraphNode]
  let outputs: [GraphNode]
  let arguments: [GraphNode]

  init(name: String, inputs: [GraphNode], outputs: [GraphNode]) {
    self.name = name
    self.inputs = inputs
    self.outputs = outputs
    func target(_ output: GraphNode) -> GraphNode {
      let first = output.origin ?? output
      if case .argument(true) = first.role { return first }
      return output
    }
    var list = outputs.map(target)
    for input in inputs where !list.contains(where: { $0 === input }) { list.append(input) }
    arguments = list
  }

  func position(of node: GraphNode) -> Int? {
    if let found = arguments.firstIndex(where: { $0 === node }) { return found }
    guard let origin = node.origin else { return nil }
    return arguments.firstIndex { $0 === origin }
  }

  func value(of node: GraphNode, _ known: inout [ObjectIdentifier: GraphValue]) throws -> GraphValue {
    if let found = known[ObjectIdentifier(node)] { return found }
    var given: [GraphValue] = []
    for input in node.inputs { given.append(try value(of: input, &known)) }
    let result = try node.compute(given)
    known[ObjectIdentifier(node)] = result
    return result
  }
}
