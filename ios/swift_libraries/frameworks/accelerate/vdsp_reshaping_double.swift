// Moves, picks and reshapes lists of Double values.
//
// Used by games that process audio or other lists of numbers.
// Uses plain Swift loops over the buffers.
//
// Main parts, in order: merging and picking, limits, sorting, stereo ramps, polar forms.

import Foundation
@_exported import Accelerate

extension vDSP {
    public static func taperedMerge<T, U>(_ vectorA: T, _ vectorB: U) -> [Double]
        where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vectorA.count)
        taperedMerge(vectorA, vectorB, result: &result)
        return result
    }

    public static func taperedMerge<T, U, V>(_ vectorA: T, _ vectorB: U, result: inout V)
        where T: AccelerateBuffer, U: AccelerateBuffer, V: AccelerateMutableBuffer, T.Element == Double,
            U.Element == Double, V.Element == Double
    {
        precondition(vectorA.count == vectorB.count && vectorA.count == result.count)
        let last = Double(Swift.max(result.count - 1, 1))
        var index = 0
        writeValues(&result, from: vectorA, vectorB) { first, second in
            defer { index += 1 }
            return first + (second - first) * Double(index) / last
        }
    }

    public static func swapElements<T, U>(_ vectorA: inout T, _ vectorB: inout U)
        where T: AccelerateMutableBuffer, U: AccelerateMutableBuffer, T.Element == Double, U.Element == Double
    {
        precondition(vectorA.count == vectorB.count)
        vectorA.withUnsafeMutableBufferPointer { first in
            vectorB.withUnsafeMutableBufferPointer { second in
                for index in first.indices { swap(&first[index], &second[index]) }
            }
        }
    }

    public static func gather<T, U>(_ vector: T, indices: U) -> [Double]
        where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == UInt
    {
        var result = [Double](repeating: 0, count: indices.count)
        gather(vector, indices: indices, result: &result)
        return result
    }

    public static func gather<T, U, V>(_ vector: T, indices: U, result: inout V)
        where T: AccelerateBuffer, U: AccelerateBuffer, V: AccelerateMutableBuffer, T.Element == Double,
            U.Element == UInt, V.Element == Double
    {
        // The places count from one.
        vector.withUnsafeBufferPointer { values in
            writeValues(&result, from: indices) { values[Int($0) - 1] }
        }
    }

    public static func compress<T, U>(_ vector: T, gatingVector: U, nonZeroGatingCount: Int?) -> [Double]
        where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        let kept = nonZeroGatingCount ?? gatingVector.withUnsafeBufferPointer { gates in
            gates.reduce(0) { $0 + ($1 != 0 ? 1 : 0) }
        }
        var result = [Double](repeating: 0, count: kept)
        compress(vector, gatingVector: gatingVector, result: &result)
        return result
    }

    public static func compress<T, U, V>(_ vector: T, gatingVector: U, result: inout V)
        where T: AccelerateBuffer, U: AccelerateBuffer, V: AccelerateMutableBuffer, T.Element == Double,
            U.Element == Double, V.Element == Double
    {
        vector.withUnsafeBufferPointer { values in
            gatingVector.withUnsafeBufferPointer { gates in
                result.withUnsafeMutableBufferPointer { output in
                    var next = 0
                    for index in 0..<Swift.min(values.count, gates.count) where gates[index] != 0 {
                        guard next < output.count else { return }
                        output[next] = values[index]
                        next += 1
                    }
                }
            }
        }
    }

    public static func invertedClip<U>(_ vector: U, to bounds: ClosedRange<Double>) -> [Double]
        where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        invertedClip(vector, to: bounds, result: &result)
        return result
    }

    public static func invertedClip<U, V>(_ vector: U, to bounds: ClosedRange<Double>, result: inout V)
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        // Values inside the range move to the end on their side of zero.
        writeValues(&result, from: vector) { value in
            if value <= bounds.lowerBound || value >= bounds.upperBound { return value }
            return value < 0 ? bounds.lowerBound : bounds.upperBound
        }
    }

    public static func limit<U>(_ vector: U, limit: Double, withOutputConstant outputConstant: Double) -> [Double]
        where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        self.limit(vector, limit: limit, withOutputConstant: outputConstant, result: &result)
        return result
    }

    public static func limit<U, V>(
        _ vector: U, limit: Double, withOutputConstant outputConstant: Double, result: inout V
    )
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        writeValues(&result, from: vector) { $0 >= limit ? outputConstant : -outputConstant }
    }

    public static func addSubtract<S, T, U, V>(
        _ vectorA: S, _ vectorB: T, addResult: inout U, subtractResult: inout V
    )
        where S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateMutableBuffer, V: AccelerateMutableBuffer,
            S.Element == Double, T.Element == Double, U.Element == Double, V.Element == Double
    {
        writeValues(&addResult, from: vectorA, vectorB) { $0 + $1 }
        writeValues(&subtractResult, from: vectorA, vectorB) { $0 - $1 }
    }

    public static func negativeAbsolute<U>(_ vector: U) -> [Double] where U: AccelerateBuffer, U.Element == Double {
        var result = [Double](repeating: 0, count: vector.count)
        negativeAbsolute(vector, result: &result)
        return result
    }

    public static func negativeAbsolute<U, V>(_ vector: U, result: inout V)
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        writeValues(&result, from: vector) { -abs($0) }
    }

    public static func signedSquare<U>(_ vector: U) -> [Double] where U: AccelerateBuffer, U.Element == Double {
        var result = [Double](repeating: 0, count: vector.count)
        signedSquare(vector, result: &result)
        return result
    }

    public static func signedSquare<U, V>(_ vector: U, result: inout V)
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        writeValues(&result, from: vector) { $0 * abs($0) }
    }

    public static func trunc<U>(_ vector: U) -> [Double] where U: AccelerateBuffer, U.Element == Double {
        var result = [Double](repeating: 0, count: vector.count)
        trunc(vector, result: &result)
        return result
    }

    public static func trunc<U, V>(_ vector: U, result: inout V)
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        writeValues(&result, from: vector) { $0.rounded(.towardZero) }
    }

    public static func sort<V>(_ vector: inout V, sortOrder: vDSP.SortOrder)
        where V: AccelerateMutableBuffer, V.Element == Double
    {
        vector.withUnsafeMutableBufferPointer { values in
            if sortOrder == .ascending { values.sort(by: <) } else { values.sort(by: >) }
        }
    }

    public static func stereoRamp<U>(
        withInitialValue initialValue: inout Double, multiplyingBy multiplierOne: U, _ multiplierTwo: U,
        increment: Double
    ) -> (firstOutput: [Double], secondOutput: [Double])
        where U: AccelerateBuffer, U.Element == Double
    {
        var first = [Double](repeating: 0, count: multiplierOne.count)
        var second = first
        formStereoRamp(
            withInitialValue: &initialValue, multiplyingBy: multiplierOne, multiplierTwo,
            increment: increment, results: &first, &second)
        return (first, second)
    }

    public static func formStereoRamp<U, V>(
        withInitialValue initialValue: inout Double, multiplyingBy multiplierOne: U, _ multiplierTwo: U,
        increment: Double, results resultOne: inout V, _ resultTwo: inout V
    )
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        var other = initialValue
        formRamp(
            withInitialValue: &initialValue, multiplyingBy: multiplierOne, increment: increment,
            result: &resultOne)
        formRamp(withInitialValue: &other, multiplyingBy: multiplierTwo, increment: increment, result: &resultTwo)
    }

    public static func copy(
        _ source: DSPDoubleSplitComplex, to destination: inout DSPDoubleSplitComplex, count: Int
    ) {
        destination.realp.update(from: source.realp, count: count)
        destination.imagp.update(from: source.imagp, count: count)
    }

    public static func rectangularToPolar<U>(_ rectangularCoordinates: U) -> [Double]
        where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: rectangularCoordinates.count)
        convert(rectangularCoordinates: rectangularCoordinates, toPolarCoordinates: &result)
        return result
    }

    public static func convert<U, V>(rectangularCoordinates: U, toPolarCoordinates polarCoordinates: inout V)
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        rectangularCoordinates.withUnsafeBufferPointer { input in
            polarCoordinates.withUnsafeMutableBufferPointer { output in
                for pair in 0..<Swift.min(input.count, output.count) / 2 {
                    let first = input[2 * pair]
                    let second = input[2 * pair + 1]
                    (
                        output[2 * pair], output[2 * pair + 1]
                    ) = (Foundation.hypot(first, second), Foundation.atan2(second, first))
                }
            }
        }
    }

    public static func polarToRectangular<U>(_ polarCoordinates: U) -> [Double]
        where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: polarCoordinates.count)
        convert(polarCoordinates: polarCoordinates, toRectangularCoordinates: &result)
        return result
    }

    public static func convert<U, V>(polarCoordinates: U, toRectangularCoordinates rectangularCoordinates: inout V)
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        polarCoordinates.withUnsafeBufferPointer { input in
            rectangularCoordinates.withUnsafeMutableBufferPointer { output in
                for pair in 0..<Swift.min(input.count, output.count) / 2 {
                    let first = input[2 * pair]
                    let second = input[2 * pair + 1]
                    (
                        output[2 * pair], output[2 * pair + 1]
                    ) = (first * Swift._cos(second), first * Swift._sin(second))
                }
            }
        }
    }
}
