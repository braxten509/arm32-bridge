// Swift ways to make, fill, read and free BNNSTensor, the array type of compiled graphs.
//
// Used by games that run graphs, and by the pixel buffer bridge.
// Uses the value readers.
//
// Main parts, in order: field access, making tensors, allocating, reading, pixel buffers.

extension BNNSTensor {
  // Shape and stride are fixed blocks of eight whole numbers in C.
  private static func fill<Block>(_ block: inout Block, _ values: [Int]) {
    withUnsafeMutableBytes(of: &block) { bytes in
      for (index, value) in values.prefix(8).enumerated() {
        bytes.storeBytes(of: value, toByteOffset: index * MemoryLayout<Int>.stride, as: Int.self)
      }
    }
  }

  private static func read<Block>(_ block: Block, _ count: Int) -> [Int] {
    return withUnsafeBytes(of: block) { bytes in
      (0 ..< count).map { bytes.load(fromByteOffset: $0 * MemoryLayout<Int>.stride, as: Int.self) }
    }
  }

  var dimensions: [Int] { return BNNSTensor.read(shape, Int(rank)) }
  var steps: [Int] { return BNNSTensor.read(stride, Int(rank)) }

  public var count: Int { return dimensions.reduce(1, *) }

  public init(dataType: BNNSDataType, shape: [Int], stride: [Int]) {
    self.init()
    precondition(shape.count <= 8 && shape.count == stride.count, "Shape and stride must match, at most 8 long.")
    rank = numericCast(shape.count)
    BNNSTensor.fill(&self.shape, shape)
    BNNSTensor.fill(&self.stride, stride)
    data_type = dataType
  }

  public init(shape: [Int], stride: [Int], dataType: BNNSDataType) {
    self.init(dataType: dataType, shape: shape, stride: stride)
  }

  public init(data: UnsafeMutableRawBufferPointer, shape: [Int], stride: [Int], dataType: BNNSDataType) {
    self.init(dataType: dataType, shape: shape, stride: stride)
    self.data = data.baseAddress
    data_size_in_bytes = numericCast(data.count)
  }

  public init<T: BNNSScalar>(data: UnsafeMutableBufferPointer<T>, shape: [Int], stride: [Int]) {
    self.init(data: UnsafeMutableRawBufferPointer(data), shape: shape, stride: stride, dataType: T.bnnsDataType)
  }

  public init<T: BNNSScalar>(initializingFrom source: some AccelerateBuffer<T>, shape: [Int], stride: [Int]) {
    self.init(dataType: T.bnnsDataType, shape: shape, stride: stride)
    allocate(initializingFrom: source)
  }

  private var span: Int {
    return zip(dimensions, steps).reduce(1) { $0 + max($1.0 - 1, 0) * abs($1.1) }
  }

  private mutating func reserve(values: Int, of type: BNNSDataType) {
    let bytes = max(values * byteCount(of: type), 1)
    data = UnsafeMutableRawPointer.allocate(byteCount: bytes, alignment: 64)
    data_size_in_bytes = numericCast(values * byteCount(of: type))
    data_type = type
  }

  public mutating func allocate<T: BNNSScalar>(initializingFrom source: some AccelerateBuffer<T>) {
    reserve(values: max(source.count, span), of: T.bnnsDataType)
    source.withUnsafeBufferPointer { values in
      if let start = values.baseAddress {
        data!.copyMemory(from: start, byteCount: values.count * MemoryLayout<T>.stride)
      }
    }
  }

  public mutating func allocate<T: BNNSScalar>(as scalarType: T.Type, count: Int) {
    reserve(values: count, of: T.bnnsDataType)
  }

  public static func allocateUninitialized(
    scalarType: any BNNSScalar.Type, shape: [Int], stride: [Int]
  ) -> BNNSTensor {
    var result = BNNSTensor(dataType: scalarType.bnnsDataType, shape: shape, stride: stride)
    result.reserve(values: result.span, of: scalarType.bnnsDataType)
    return result
  }

  public static func allocate<C: AccelerateBuffer>(
    initializingFrom source: C, shape: [Int], stride: [Int]
  ) -> BNNSTensor where C.Element: BNNSScalar {
    var result = BNNSTensor(dataType: C.Element.bnnsDataType, shape: shape, stride: stride)
    result.allocate(initializingFrom: source)
    return result
  }

  public static func allocate<T: BNNSScalar>(repeating repeatedValue: T, shape: [Int], stride: [Int]) -> BNNSTensor {
    var result = allocateUninitialized(scalarType: T.self, shape: shape, stride: stride)
    let room = result.span
    result.data!.bindMemory(to: T.self, capacity: max(room, 1)).initialize(repeating: repeatedValue, count: room)
    return result
  }

  public func deallocate() {
    data?.deallocate()
  }

  // Value positions in row major order: the last index runs fastest.
  var positions: [Int] {
    var all = [0]
    for (length, step) in zip(dimensions, steps) {
      all = all.flatMap { base in (0 ..< length).map { base + $0 * step } }
    }
    return all
  }

  func values() -> [Double] {
    guard let start = data else { return [] }
    return positions.map { loadValue(start, at: $0, type: data_type) }
  }

  func setValues(_ values: [Double]) {
    guard let start = data else { return }
    for (value, place) in zip(values, positions) { storeValue(value, to: start, at: place, type: data_type) }
  }

  public func makeArray<T: BNNSScalar>(of scalarType: T.Type) -> [T] {
    guard let start = data else { return [] }
    precondition(T.bnnsDataType == data_type, "The tensor holds another type.")
    return positions.map { (start + $0 * MemoryLayout<T>.stride).load(as: T.self) }
  }
}

extension vImage.PixelBuffer where Format: StaticPixelFormat, Format.ComponentType: BNNSScalar {
  // The picture as a rows, columns, channels tensor that shares its memory.
  public func withBNNSTensor<R>(_ body: (BNNSTensor) throws -> R) rethrows -> R {
    let channels = Format.channelCount
    var tensor = BNNSTensor(
      dataType: Format.ComponentType.bnnsDataType, shape: [height, width, channels],
      stride: [rowStride, channels, 1])
    tensor.data = pixelData(planes[0])
    tensor.data_size_in_bytes = numericCast(planes[0].rowBytes * height)
    return try withExtendedLifetime(owners) { try body(tensor) }
  }
}
