// Clips, interpolates, fills and ramps lists of numbers, for Float values.
//
// Used by games that process audio or other lists of numbers.
// Uses plain Swift loops, which the compiler turns into vector instructions.
//
// Main parts, in order: limits, interpolation, filling, ramps.

@_exported import Accelerate

extension vDSP {
    public static func clip<U>(_ vector: U, to bounds: ClosedRange<Float>) -> [Float]
    where U: AccelerateBuffer, U.Element == Float
    {
        var result = [Float](repeating: 0, count: vector.count)
        clip(vector, to: bounds, result: &result)
        return result
    }

    public static func clip<U, Output>(_ vector: U, to bounds: ClosedRange<Float>, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Float, Output.Element == Float
    {
        writeValues(&result, from: vector) { value in
            Swift.min(Swift.max(value, bounds.lowerBound), bounds.upperBound)
        }
    }

    public static func threshold<U>(
        _ vector: U,
        to lowerBound: Float,
        with rule: vDSP.ThresholdRule<Float>
    ) -> [Float]
    where U: AccelerateBuffer, U.Element == Float
    {
        var result = [Float](repeating: 0, count: vector.count)
        threshold(vector, to: lowerBound, with: rule, result: &result)
        return result
    }

    public static func threshold<U, Output>(
        _ vector: U,
        to lowerBound: Float,
        with rule: vDSP.ThresholdRule<Float>,
        result: inout Output
    )
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Float, Output.Element == Float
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
        using interpolationConstant: Float
    ) -> [Float]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Float, U.Element == Float
    {
        var result = [Float](repeating: 0, count: min(vectorA.count, vectorB.count))
        linearInterpolate(vectorA, vectorB, using: interpolationConstant, result: &result)
        return result
    }

    public static func linearInterpolate<T, U, Output>(
        _ vectorA: T,
        _ vectorB: U,
        using interpolationConstant: Float,
        result: inout Output
    )
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Float,
        U.Element == Float, Output.Element == Float
    {
        writeValues(&result, from: vectorA, vectorB) { left, right in
            left + interpolationConstant * (right - left)
        }
    }

    public static func linearInterpolate<T, U>(elementsOf vector: T, using controlVector: U) -> [Float]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Float, U.Element == Float
    {
        var result = [Float](repeating: 0, count: controlVector.count)
        linearInterpolate(elementsOf: vector, using: controlVector, result: &result)
        return result
    }

    public static func linearInterpolate<T, U, Output>(
        elementsOf vector: T,
        using controlVector: U,
        result: inout Output
    )
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Float,
        U.Element == Float, Output.Element == Float
    {
        vector.withUnsafeBufferPointer { table in
            writeValues(&result, from: controlVector) { position in
                interpolated(table, at: position)
            }
        }
    }

    public static func linearInterpolate<T, U, Output>(values: T, atIndices indices: U, result: inout Output)
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Float,
        U.Element == Float, Output.Element == Float
    {
        let samples = values.withUnsafeBufferPointer { Array($0) }
        let positions = indices.withUnsafeBufferPointer { Array($0) }
        spread(samples, at: positions, into: &result)
    }

    public static func linearInterpolate<T, U>(values: T, atIndices indices: U) -> [Float]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Float, U.Element == Float
    {
        let samples = values.withUnsafeBufferPointer { Array($0) }
        let positions = indices.withUnsafeBufferPointer { Array($0) }
        var result = [Float](repeating: 0, count: positions.last.map { Int($0) + 1 } ?? 0)
        spread(samples, at: positions, into: &result)
        return result
    }

    public static func linearInterpolate<T, U, Output>(
        lookupTable: T,
        withOffsets offsets: U,
        scale: Float = 1,
        baseOffset: Float = 0,
        result: inout Output
    )
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Float,
        U.Element == Float, Output.Element == Float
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
        scale: Float = 1,
        baseOffset: Float = 0
    ) -> [Float]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Float, U.Element == Float
    {
        var result = [Float](repeating: 0, count: offsets.count)
        linearInterpolate(
            lookupTable: lookupTable, withOffsets: offsets, scale: scale, baseOffset: baseOffset,
            result: &result)
        return result
    }

    public static func fill<V>(_ vector: inout V, with value: Float)
    where V: AccelerateMutableBuffer, V.Element == Float
    {
        vector.withUnsafeMutableBufferPointer { output in
            for index in output.indices { output[index] = value }
        }
    }

    public static func clear<V>(_ vector: inout V)
    where V: AccelerateMutableBuffer, V.Element == Float
    {
        vector.withUnsafeMutableBufferPointer { output in
            for index in output.indices { output[index] = 0 }
        }
    }

    public static func reverse<V>(_ vector: inout V)
    where V: AccelerateMutableBuffer, V.Element == Float
    {
        vector.withUnsafeMutableBufferPointer { output in output.reverse() }
    }

    public static func formRamp<V>(withInitialValue initialValue: Float, increment: Float, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Float
    {
        number(&result) { index, _ in initialValue + Float(index) * increment }
    }

    public static func formRamp<V>(in range: ClosedRange<Float>, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Float
    {
        formRamp(from: range.lowerBound, through: range.upperBound, result: &result)
    }

    public static func formRamp<V>(from start: Float, through end: Float, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Float
    {
        number(&result) { index, count in
            count < 2 ? start : start + Float(index) * (end - start) / Float(count - 1)
        }
    }

    public static func ramp(withInitialValue initialValue: Float, increment: Float, count: Int) -> [Float] {
        var result = [Float](repeating: 0, count: count)
        formRamp(withInitialValue: initialValue, increment: increment, result: &result)
        return result
    }

    public static func ramp(in range: ClosedRange<Float>, count: Int) -> [Float] {
        var result = [Float](repeating: 0, count: count)
        formRamp(in: range, result: &result)
        return result
    }

    public static func ramp(from start: Float, through end: Float, count: Int) -> [Float] {
        var result = [Float](repeating: 0, count: count)
        formRamp(from: start, through: end, result: &result)
        return result
    }

    public static func formRamp<U, Output>(
        withInitialValue initialValue: inout Float,
        multiplyingBy vector: U,
        increment: Float,
        result: inout Output
    )
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Float, Output.Element == Float
    {
        let start = initialValue
        var index = 0
        writeValues(&result, from: vector) { value in
            defer { index += 1 }
            return (start + Float(index) * increment) * value
        }
        initialValue = start + Float(index) * increment
    }

    public static func ramp<U>(
        withInitialValue initialValue: inout Float,
        multiplyingBy vector: U,
        increment: Float
    ) -> [Float]
    where U: AccelerateBuffer, U.Element == Float
    {
        var result = [Float](repeating: 0, count: vector.count)
        formRamp(
            withInitialValue: &initialValue, multiplyingBy: vector, increment: increment,
            result: &result)
        return result
    }
}
