// Changes whole lists between number types, returning new lists of the asked type.
//
// Used by games that read audio or pixel samples kept as whole numbers.
// Uses the conversion calls in the file of conversions beside this one.
//
// Main parts, in order: the allowed types, half precision, whole to floating point, floating point to whole.

@_exported import Accelerate

public protocol vDSP_IntegerConvertable {}

extension UInt8: vDSP_IntegerConvertable {}
extension UInt16: vDSP_IntegerConvertable {}
extension UInt32: vDSP_IntegerConvertable {}
extension Int8: vDSP_IntegerConvertable {}
extension Int16: vDSP_IntegerConvertable {}
extension Int32: vDSP_IntegerConvertable {}

public protocol vDSP_FloatingPointConvertable {}

extension Float: vDSP_FloatingPointConvertable {}
extension Double: vDSP_FloatingPointConvertable {}

extension vDSP {
    public static func float16ToFloat<U: AccelerateBuffer>(_ source: U) -> [Float] where U.Element == Float16 {
        var result = [Float](repeating: 0, count: source.count)
        convertElements(of: source, to: &result)
        return result
    }

    public static func floatToFloat16<U: AccelerateBuffer>(_ source: U) -> [Float16] where U.Element == Float {
        var result = [Float16](repeating: 0, count: source.count)
        convertElements(of: source, to: &result)
        return result
    }

    public static func floatToDouble<U: AccelerateBuffer>(_ source: U) -> [Double] where U.Element == Float {
        source.withUnsafeBufferPointer { values in values.map { Double($0) } }
    }

    public static func doubleToFloat<U: AccelerateBuffer>(_ source: U) -> [Float] where U.Element == Double {
        source.withUnsafeBufferPointer { values in values.map { Float($0) } }
    }

    public static func integerToFloatingPoint<T: AccelerateBuffer, U: vDSP_FloatingPointConvertable>(
        _ vector: T, floatingPointType: U.Type
    ) -> [U] where T.Element == UInt8 {
        widened(vector)
    }

    public static func integerToFloatingPoint<T: AccelerateBuffer, U: vDSP_FloatingPointConvertable>(
        _ vector: T, floatingPointType: U.Type
    ) -> [U] where T.Element == UInt16 {
        widened(vector)
    }

    public static func integerToFloatingPoint<T: AccelerateBuffer, U: vDSP_FloatingPointConvertable>(
        _ vector: T, floatingPointType: U.Type
    ) -> [U] where T.Element == UInt32 {
        widened(vector)
    }

    public static func integerToFloatingPoint<T: AccelerateBuffer, U: vDSP_FloatingPointConvertable>(
        _ vector: T, floatingPointType: U.Type
    ) -> [U] where T.Element == Int8 {
        widened(vector)
    }

    public static func integerToFloatingPoint<T: AccelerateBuffer, U: vDSP_FloatingPointConvertable>(
        _ vector: T, floatingPointType: U.Type
    ) -> [U] where T.Element == Int16 {
        widened(vector)
    }

    public static func integerToFloatingPoint<T: AccelerateBuffer, U: vDSP_FloatingPointConvertable>(
        _ vector: T, floatingPointType: U.Type
    ) -> [U] where T.Element == Int32 {
        widened(vector)
    }

    public static func floatingPointToInteger<T: AccelerateBuffer, U: vDSP_IntegerConvertable>(
        _ vector: T, integerType: U.Type, rounding: vDSP.RoundingMode
    ) -> [U] where T.Element == Float {
        narrowed(vector, rounding)
    }

    public static func floatingPointToInteger<T: AccelerateBuffer, U: vDSP_IntegerConvertable>(
        _ vector: T, integerType: U.Type, rounding: vDSP.RoundingMode
    ) -> [U] where T.Element == Double {
        narrowed(vector, rounding)
    }
}

// The asked types are only the two floating point ones, so the cast always holds.
private func widened<T: AccelerateBuffer, U>(_ vector: T) -> [U] where T.Element: BinaryInteger {
    vector.withUnsafeBufferPointer { values in
        if U.self == Float.self { return values.map { Float($0) } as! [U] }
        return values.map { Double($0) } as! [U]
    }
}

private func narrowed<T: AccelerateBuffer, U>(_ vector: T, _ rounding: vDSP.RoundingMode) -> [U]
where T.Element: BinaryFloatingPoint {
    func clamped<Whole: FixedWidthInteger>(_ type: Whole.Type) -> [U] {
        vector.withUnsafeBufferPointer { values in
            values.map { value -> Whole in
                let rule: FloatingPointRoundingRule = rounding == .towardZero ? .towardZero : .toNearestOrEven
                let rounded = Double(value).rounded(rule)
                if rounded.isNaN { return 0 }
                return Whole(Swift.max(Swift.min(rounded, Double(Whole.max)), Double(Whole.min)))
            } as! [U]
        }
    }
    if U.self == UInt8.self { return clamped(UInt8.self) }
    if U.self == UInt16.self { return clamped(UInt16.self) }
    if U.self == UInt32.self { return clamped(UInt32.self) }
    if U.self == Int8.self { return clamped(Int8.self) }
    if U.self == Int16.self { return clamped(Int16.self) }
    return clamped(Int32.self)
}
