// Clips, interpolates, fills and ramps lists of numbers, for Double values.
//
// Used by games that process audio or other lists of numbers.
// Uses plain Swift loops, which the compiler turns into vector instructions.
//
// Main parts, in order: limits, interpolation, filling, ramps.

@_exported import Accelerate

extension vDSP {
    public static func clip<U>(_ vector: U, to bounds: ClosedRange<Double>) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        clip(vector, to: bounds, result: &result)
        return result
    }

    public static func clip<U, Output>(_ vector: U, to bounds: ClosedRange<Double>, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: vector) { value in
            Swift.min(Swift.max(value, bounds.lowerBound), bounds.upperBound)
        }
    }

    public static func threshold<U>(
        _ vector: U,
        to lowerBound: Double,
        with rule: vDSP.ThresholdRule<Double>
    ) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        threshold(vector, to: lowerBound, with: rule, result: &result)
        return result
    }

    public static func threshold<U, Output>(
        _ vector: U,
        to lowerBound: Double,
        with rule: vDSP.ThresholdRule<Double>,
        result: inout Output
    )
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: vector) { value in
            switch rule {
            case .clampToThreshold: return value < lowerBound ? lowerBound : value
            case .zeroFill: return value < lowerBound ? 0 : value
            case .signedConstant(let constant): return value < lowerBound ? -constant : constant
            }
        }
    }

    public static func linearInterpolate<T, U>(
        _ vectorA: T,
        _ vectorB: U,
        using interpolationConstant: Double
    ) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: min(vectorA.count, vectorB.count))
        linearInterpolate(vectorA, vectorB, using: interpolationConstant, result: &result)
        return result
    }

    public static func linearInterpolate<T, U, Output>(
        _ vectorA: T,
        _ vectorB: U,
        using interpolationConstant: Double,
        result: inout Output
    )
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: vectorA, vectorB) { left, right in
            left + interpolationConstant * (right - left)
        }
    }

    public static func linearInterpolate<T, U>(elementsOf vector: T, using controlVector: U) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: controlVector.count)
        linearInterpolate(elementsOf: vector, using: controlVector, result: &result)
        return result
    }

    public static func linearInterpolate<T, U, Output>(
        elementsOf vector: T,
        using controlVector: U,
        result: inout Output
    )
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        vector.withUnsafeBufferPointer { table in
            writeValues(&result, from: controlVector) { position in
                interpolated(table, at: position)
            }
        }
    }

    public static func linearInterpolate<T, U, Output>(values: T, atIndices indices: U, result: inout Output)
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        let samples = values.withUnsafeBufferPointer { Array($0) }
        let positions = indices.withUnsafeBufferPointer { Array($0) }
        spread(samples, at: positions, into: &result)
    }

    public static func linearInterpolate<T, U>(values: T, atIndices indices: U) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        let samples = values.withUnsafeBufferPointer { Array($0) }
        let positions = indices.withUnsafeBufferPointer { Array($0) }
        var result = [Double](repeating: 0, count: positions.last.map { Int($0) + 1 } ?? 0)
        spread(samples, at: positions, into: &result)
        return result
    }

    public static func linearInterpolate<T, U, Output>(
        lookupTable: T,
        withOffsets offsets: U,
        scale: Double = 1,
        baseOffset: Double = 0,
        result: inout Output
    )
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        lookupTable.withUnsafeBufferPointer { table in
            writeValues(&result, from: offsets) { offset in
                interpolated(table, at: scale * offset + baseOffset)
            }
        }
    }

    public static func linearInterpolate<T, U>(
        lookupTable: T,
        withOffsets offsets: U,
        scale: Double = 1,
        baseOffset: Double = 0
    ) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: offsets.count)
        linearInterpolate(
            lookupTable: lookupTable, withOffsets: offsets, scale: scale, baseOffset: baseOffset,
            result: &result)
        return result
    }

    public static func fill<V>(_ vector: inout V, with value: Double)
    where V: AccelerateMutableBuffer, V.Element == Double
    {
        vector.withUnsafeMutableBufferPointer { output in
            for index in output.indices { output[index] = value }
        }
    }

    public static func clear<V>(_ vector: inout V)
    where V: AccelerateMutableBuffer, V.Element == Double
    {
        vector.withUnsafeMutableBufferPointer { output in
            for index in output.indices { output[index] = 0 }
        }
    }

    public static func reverse<V>(_ vector: inout V)
    where V: AccelerateMutableBuffer, V.Element == Double
    {
        vector.withUnsafeMutableBufferPointer { output in output.reverse() }
    }

    public static func formRamp<V>(withInitialValue initialValue: Double, increment: Double, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Double
    {
        number(&result) { index, _ in initialValue + Double(index) * increment }
    }

    public static func formRamp<V>(in range: ClosedRange<Double>, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Double
    {
        formRamp(from: range.lowerBound, through: range.upperBound, result: &result)
    }

    public static func formRamp<V>(from start: Double, through end: Double, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Double
    {
        number(&result) { index, count in
            count < 2 ? start : start + Double(index) * (end - start) / Double(count - 1)
        }
    }

    public static func ramp(withInitialValue initialValue: Double, increment: Double, count: Int) -> [Double] {
        var result = [Double](repeating: 0, count: count)
        formRamp(withInitialValue: initialValue, increment: increment, result: &result)
        return result
    }

    public static func ramp(in range: ClosedRange<Double>, count: Int) -> [Double] {
        var result = [Double](repeating: 0, count: count)
        formRamp(in: range, result: &result)
        return result
    }

    public static func ramp(from start: Double, through end: Double, count: Int) -> [Double] {
        var result = [Double](repeating: 0, count: count)
        formRamp(from: start, through: end, result: &result)
        return result
    }

    public static func formRamp<U, Output>(
        withInitialValue initialValue: inout Double,
        multiplyingBy vector: U,
        increment: Double,
        result: inout Output
    )
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        let start = initialValue
        var index = 0
        writeValues(&result, from: vector) { value in
            defer { index += 1 }
            return (start + Double(index) * increment) * value
        }
        initialValue = start + Double(index) * increment
    }

    public static func ramp<U>(
        withInitialValue initialValue: inout Double,
        multiplyingBy vector: U,
        increment: Double
    ) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        formRamp(
            withInitialValue: &initialValue, multiplyingBy: vector, increment: increment,
            result: &result)
        return result
    }
}
