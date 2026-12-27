// Changes lists of numbers from one number type to another
//
// Used by games that process audio or other lists of numbers.
// Uses Plain Swift loops, one value at a time.
//
// Main parts, in order: to floating point, to whole numbers.

@_exported import Accelerate

extension vDSP {
    public enum RoundingMode {
        case towardZero
        case towardNearestInteger
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == UInt8, V.Element == Float
    {
        writeValues(&destination, from: source) { Float($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == UInt8, V.Element == Double
    {
        writeValues(&destination, from: source) { Double($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == UInt16, V.Element == Float
    {
        writeValues(&destination, from: source) { Float($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == UInt16, V.Element == Double
    {
        writeValues(&destination, from: source) { Double($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == UInt32, V.Element == Float
    {
        writeValues(&destination, from: source) { Float($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == UInt32, V.Element == Double
    {
        writeValues(&destination, from: source) { Double($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Int8, V.Element == Float
    {
        writeValues(&destination, from: source) { Float($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Int8, V.Element == Double
    {
        writeValues(&destination, from: source) { Double($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Int16, V.Element == Float
    {
        writeValues(&destination, from: source) { Float($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Int16, V.Element == Double
    {
        writeValues(&destination, from: source) { Double($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Int32, V.Element == Float
    {
        writeValues(&destination, from: source) { Float($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Int32, V.Element == Double
    {
        writeValues(&destination, from: source) { Double($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float, V.Element == Double
    {
        writeValues(&destination, from: source) { Double($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Float
    {
        writeValues(&destination, from: source) { Float($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float16, V.Element == Float
    {
        writeValues(&destination, from: source) { Float($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float, V.Element == Float16
    {
        writeValues(&destination, from: source) { Float16($0) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float, V.Element == Int32
    {
        writeValues(&destination, from: source) { Int32(clamping: wholeNumber($0, rounding)) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Int32
    {
        writeValues(&destination, from: source) { Int32(clamping: wholeNumber($0, rounding)) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float, V.Element == UInt16
    {
        writeValues(&destination, from: source) { UInt16(clamping: wholeNumber($0, rounding)) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == UInt16
    {
        writeValues(&destination, from: source) { UInt16(clamping: wholeNumber($0, rounding)) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float, V.Element == UInt32
    {
        writeValues(&destination, from: source) { UInt32(clamping: wholeNumber($0, rounding)) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == UInt32
    {
        writeValues(&destination, from: source) { UInt32(clamping: wholeNumber($0, rounding)) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float, V.Element == Int16
    {
        writeValues(&destination, from: source) { Int16(clamping: wholeNumber($0, rounding)) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Int16
    {
        writeValues(&destination, from: source) { Int16(clamping: wholeNumber($0, rounding)) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float, V.Element == Int8
    {
        writeValues(&destination, from: source) { Int8(clamping: wholeNumber($0, rounding)) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Int8
    {
        writeValues(&destination, from: source) { Int8(clamping: wholeNumber($0, rounding)) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float, V.Element == UInt8
    {
        writeValues(&destination, from: source) { UInt8(clamping: wholeNumber($0, rounding)) }
    }

    public static func convertElements<U, V>(of source: U, to destination: inout V, rounding: vDSP.RoundingMode)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == UInt8
    {
        writeValues(&destination, from: source) { UInt8(clamping: wholeNumber($0, rounding)) }
    }
}

// Values too large for an integer stop at the ends instead of trapping.
private func wholeNumber<Value: BinaryFloatingPoint>(_ value: Value, _ rounding: vDSP.RoundingMode) -> Int64 {
    let rounded = rounding == .towardZero ? value.rounded(.towardZero) : value.rounded(.toNearestOrEven)
    if rounded.isNaN { return 0 }
    return Int64(Swift.max(Swift.min(Double(rounded), 1e18), -1e18))
}
