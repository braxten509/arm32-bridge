// The number types a neural network array can hold, and how single values are read and written.
//
// Used by every BNNS operation; all of them compute in double precision and convert at the edges.
// Uses the C BNNSDataType values.
//
// Main parts, in order: the namespace, type numbers, Swift scalar types, reading a value, writing a value.

public enum BNNS {}

// The high bits of a type number say the family, the low byte the width in bits.
func dataTypeNumber(_ type: BNNSDataType) -> UInt32 {
  return withUnsafeBytes(of: type) { $0.load(as: UInt32.self) }
}

func dataType(_ number: UInt32) -> BNNSDataType {
  return foreignValue(Int(number), as: BNNSDataType.self)
}

func byteCount(of type: BNNSDataType) -> Int {
  return max(Int(dataTypeNumber(type) & 0xff) / 8, 1)
}

extension BNNSDataType {
  public static var float16: BNNSDataType { return dataType(0x10010) }
  public static var float: BNNSDataType { return dataType(0x10020) }
  public static var int8: BNNSDataType { return dataType(0x20008) }
  public static var int16: BNNSDataType { return dataType(0x20010) }
  public static var int32: BNNSDataType { return dataType(0x20020) }
  public static var uint8: BNNSDataType { return dataType(0x40008) }
  public static var uint16: BNNSDataType { return dataType(0x40010) }
  public static var uint32: BNNSDataType { return dataType(0x40020) }
  public static var indexed8: BNNSDataType { return dataType(0x80008) }
}

public var BNNSDataTypeFloat16: BNNSDataType { return .float16 }
public var BNNSDataTypeFloat32: BNNSDataType { return .float }
public var BNNSDataTypeInt8: BNNSDataType { return .int8 }
public var BNNSDataTypeInt16: BNNSDataType { return .int16 }
public var BNNSDataTypeInt32: BNNSDataType { return .int32 }
public var BNNSDataTypeIndexed8: BNNSDataType { return .indexed8 }

public protocol BNNSScalar {
  static var bnnsDataType: BNNSDataType { get }
}

extension Float: BNNSScalar { public static var bnnsDataType: BNNSDataType { return .float } }
extension Float16: BNNSScalar { public static var bnnsDataType: BNNSDataType { return .float16 } }
extension Int8: BNNSScalar { public static var bnnsDataType: BNNSDataType { return .int8 } }
extension Int16: BNNSScalar { public static var bnnsDataType: BNNSDataType { return .int16 } }
extension Int32: BNNSScalar { public static var bnnsDataType: BNNSDataType { return .int32 } }
extension UInt8: BNNSScalar { public static var bnnsDataType: BNNSDataType { return .uint8 } }
extension UInt16: BNNSScalar { public static var bnnsDataType: BNNSDataType { return .uint16 } }
extension UInt32: BNNSScalar { public static var bnnsDataType: BNNSDataType { return .uint32 } }
extension Bool: BNNSScalar { public static var bnnsDataType: BNNSDataType { return dataType(0x100008) } }
extension Int64: BNNSScalar { public static var bnnsDataType: BNNSDataType { return dataType(0x20040) } }
extension UInt64: BNNSScalar { public static var bnnsDataType: BNNSDataType { return dataType(0x40040) } }

// A block of values of one type; indices count values, not bytes.
func loadValue(_ data: UnsafeRawPointer, at index: Int, type: BNNSDataType) -> Double {
  let number = dataTypeNumber(type)
  let place = data + index * byteCount(of: type)
  switch number {
  case 0x10010: return Double(place.load(as: Float16.self))
  case 0x10020: return Double(place.load(as: Float.self))
  case 0x10040: return place.load(as: Double.self)
  case 0x20008: return Double(place.load(as: Int8.self))
  case 0x20010: return Double(place.load(as: Int16.self))
  case 0x20020: return Double(place.load(as: Int32.self))
  case 0x20040: return Double(place.load(as: Int64.self))
  case 0x40010: return Double(place.load(as: UInt16.self))
  case 0x40020: return Double(place.load(as: UInt32.self))
  case 0x40040: return Double(place.load(as: UInt64.self))
  default: return Double(place.load(as: UInt8.self))
  }
}

private func whole<T: FixedWidthInteger>(_ value: Double, _ type: T.Type) -> T {
  let rounded = value.rounded()
  if rounded.isNaN { return 0 }
  if rounded >= Double(T.max) { return T.max }
  if rounded <= Double(T.min) { return T.min }
  return T(rounded)
}

func storeValue(_ value: Double, to data: UnsafeMutableRawPointer, at index: Int, type: BNNSDataType) {
  let number = dataTypeNumber(type)
  let place = data + index * byteCount(of: type)
  switch number {
  case 0x10010: place.storeBytes(of: Float16(value), as: Float16.self)
  case 0x10020: place.storeBytes(of: Float(value), as: Float.self)
  case 0x10040: place.storeBytes(of: value, as: Double.self)
  case 0x20008: place.storeBytes(of: whole(value, Int8.self), as: Int8.self)
  case 0x20010: place.storeBytes(of: whole(value, Int16.self), as: Int16.self)
  case 0x20020: place.storeBytes(of: whole(value, Int32.self), as: Int32.self)
  case 0x20040: place.storeBytes(of: whole(value, Int64.self), as: Int64.self)
  case 0x40010: place.storeBytes(of: whole(value, UInt16.self), as: UInt16.self)
  case 0x40020: place.storeBytes(of: whole(value, UInt32.self), as: UInt32.self)
  case 0x40040: place.storeBytes(of: whole(value, UInt64.self), as: UInt64.self)
  case 0x100008: place.storeBytes(of: value != 0 ? 1 : 0, as: UInt8.self)
  default: place.storeBytes(of: whole(value, UInt8.self), as: UInt8.self)
  }
}
