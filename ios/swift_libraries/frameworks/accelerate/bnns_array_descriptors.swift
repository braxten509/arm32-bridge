// Swift ways to make, fill, read and free the C array descriptor of BNNS.
//
// Used by games that hand their data to neural network layers.
// Uses the shapes and the value readers.
//
// Main parts, in order: making descriptors, allocating, random contents, reading and writing values.

extension BNNSNDArrayDescriptor {
  public init(dataType: BNNSDataType, shape: BNNS.Shape) {
    self.init()
    let parts = shape.parts
    layout = shape.layout
    size = shape.size
    stride = eight(parts.stride)
    data_type = dataType
    data_scale = 1
    data_bias = 0
  }

  public init?(data: UnsafeMutableRawBufferPointer, scalarType: any BNNSScalar.Type, shape: BNNS.Shape) {
    self.init(data: data, scalarType: scalarType, shape: shape, batchSize: 1)
  }

  public init?(
    data: UnsafeMutableRawBufferPointer, scalarType: any BNNSScalar.Type, shape: BNNS.Shape, batchSize: Int
  ) {
    self.init(dataType: scalarType.bnnsDataType, shape: shape)
    let needed = shape.batchStride * batchSize * byteCount(of: scalarType.bnnsDataType)
    guard data.count >= needed else { return nil }
    self.data = data.baseAddress
  }

  public init?<T: BNNSScalar>(data: UnsafeMutableBufferPointer<T>, shape: BNNS.Shape) {
    self.init(data: data, shape: shape, batchSize: 1)
  }

  public init?<T: BNNSScalar>(data: UnsafeMutableBufferPointer<T>, shape: BNNS.Shape, batchSize: Int) {
    self.init(data: UnsafeMutableRawBufferPointer(data), scalarType: T.self, shape: shape, batchSize: batchSize)
  }

  public static func allocateUninitialized(
    scalarType: any BNNSScalar.Type, shape: BNNS.Shape, batchSize: Int = 1
  ) -> BNNSNDArrayDescriptor {
    var result = BNNSNDArrayDescriptor(dataType: scalarType.bnnsDataType, shape: shape)
    let bytes = max(shape.batchStride * batchSize * byteCount(of: scalarType.bnnsDataType), 1)
    result.data = UnsafeMutableRawPointer.allocate(byteCount: bytes, alignment: 64)
    return result
  }

  public static func allocate<C: Collection>(
    initializingFrom source: C, shape: BNNS.Shape, batchSize: Int = 1
  ) -> BNNSNDArrayDescriptor where C.Element: BNNSScalar {
    let result = allocateUninitialized(scalarType: C.Element.self, shape: shape, batchSize: batchSize)
    let room = shape.batchStride * batchSize
    var place = result.data!.bindMemory(to: C.Element.self, capacity: max(room, 1))
    for value in source.prefix(room) {
      place.initialize(to: value)
      place += 1
    }
    return result
  }

  public static func allocate<T: BNNSScalar>(
    repeating repeatedValue: T, shape: BNNS.Shape, batchSize: Int = 1
  ) -> BNNSNDArrayDescriptor {
    let values = repeatElement(repeatedValue, count: shape.batchStride * batchSize)
    return allocate(initializingFrom: values, shape: shape, batchSize: batchSize)
  }

  public static func allocate<Scalar: BNNSScalar & FixedWidthInteger, Generator: RandomNumberGenerator>(
    randomIn range: ClosedRange<Scalar>, using generator: inout Generator, shape: BNNS.Shape, batchSize: Int = 1
  ) -> BNNSNDArrayDescriptor {
    let values = (0 ..< shape.batchStride * batchSize).map { _ in Scalar.random(in: range, using: &generator) }
    return allocate(initializingFrom: values, shape: shape, batchSize: batchSize)
  }

  public static func allocate<Scalar: BNNSScalar & BinaryFloatingPoint, Generator: RandomNumberGenerator>(
    randomIn range: ClosedRange<Scalar>, using generator: inout Generator, shape: BNNS.Shape, batchSize: Int = 1
  ) -> BNNSNDArrayDescriptor where Scalar.RawSignificand: FixedWidthInteger {
    let values = (0 ..< shape.batchStride * batchSize).map { _ in Scalar.random(in: range, using: &generator) }
    return allocate(initializingFrom: values, shape: shape, batchSize: batchSize)
  }

  public static func allocate<Scalar: BNNSScalar & FixedWidthInteger>(
    randomIn range: ClosedRange<Scalar>, shape: BNNS.Shape, batchSize: Int = 1
  ) -> BNNSNDArrayDescriptor {
    var generator = SystemRandomNumberGenerator()
    return allocate(randomIn: range, using: &generator, shape: shape, batchSize: batchSize)
  }

  public static func allocate<Scalar: BNNSScalar & BinaryFloatingPoint>(
    randomIn range: ClosedRange<Scalar>, shape: BNNS.Shape, batchSize: Int = 1
  ) -> BNNSNDArrayDescriptor where Scalar.RawSignificand: FixedWidthInteger {
    var generator = SystemRandomNumberGenerator()
    return allocate(randomIn: range, using: &generator, shape: shape, batchSize: batchSize)
  }

  public var shape: BNNS.Shape {
    let number = Int(withUnsafeBytes(of: layout) { $0.load(as: UInt32.self) })
    let rank = max(number >> 16, 1)
    let layouts = BNNS.DataLayout.allCases
    let found = layouts.first { $0.number == number }
    return BNNS.Shape(list(size, count: rank), dataLayout: found, stride: list(stride, count: rank))
  }

  public var dataSize: Int {
    return shape.batchStride * byteCount(of: data_type)
  }

  public func deallocate() {
    data?.deallocate()
  }

  // The sizes of one sample, without the unused dimensions.
  var dimensions: [Int] {
    return shape.parts.size
  }

  var sampleCount: Int {
    return dimensions.reduce(1, *)
  }

  // Where each value of a batch sits, the first index of a sample running fastest.
  func positions(samples: Int) -> [Int] {
    let parts = shape.parts
    let steps = resolvedSteps(parts.size, parts.stride, layout: parts.layout.number)
    var single = [0]
    for (length, step) in zip(parts.size, steps) {
      single = (0 ..< length).flatMap { index in single.map { $0 + index * step } }
    }
    let span = stepSpan(parts.size, steps)
    return (0 ..< samples).flatMap { sample in single.map { $0 + sample * span } }
  }

  // Stored whole numbers are scaled and shifted into real values.
  private var scaling: (scale: Double, bias: Double) {
    if dataTypeNumber(data_type) & 0x10000 != 0 { return (1, 0) }
    return (data_scale == 0 ? 1 : Double(data_scale), Double(data_bias))
  }

  func values(samples: Int = 1) -> [Double] {
    guard let start = data else { return [] }
    if dataTypeNumber(data_type) == 0x80008, let table = table_data {
      return positions(samples: samples).map { place in
        let entry = Int((start + place).load(as: UInt8.self))
        return loadValue(table, at: entry, type: table_data_type)
      }
    }
    let change = scaling
    return positions(samples: samples).map { place in
      loadValue(start, at: place, type: data_type) * change.scale + change.bias
    }
  }

  func setValues(_ values: [Double], samples: Int = 1) {
    guard let start = data else { return }
    let change = scaling
    for (value, place) in zip(values, positions(samples: samples)) {
      storeValue((value - change.bias) / change.scale, to: start, at: place, type: data_type)
    }
  }

  public func makeArray<T: BNNSScalar>(of scalarType: T.Type, batchSize: Int = 1) -> [T]? {
    guard data != nil, T.bnnsDataType == data_type else { return nil }
    let start = data!
    return positions(samples: batchSize).map { (start + $0 * MemoryLayout<T>.stride).load(as: T.self) }
  }
}
