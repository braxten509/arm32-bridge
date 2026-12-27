// Facts about lists of Float values: sums, spread, distances.
//
// Used by games that process audio or other lists of numbers.
// Uses plain Swift loops over the buffers.
//
// Main parts, in order: sums, spread, distances.

import Foundation
@_exported import Accelerate

extension vDSP {
    public static func sumAndSumOfSquares<U>(_ vector: U) -> (elementsSum: Float, squaresSum: Float)
        where U: AccelerateBuffer, U.Element == Float
    {
        (sum(vector), sumOfSquares(vector))
    }

    public static func sumOfMagnitudes<U>(_ vector: U) -> Float where U: AccelerateBuffer, U.Element == Float {
        reduceValues(vector, 0) { $0 + abs($1) }
    }

    public static func indexOfMaximumMagnitude<U>(_ vector: U) -> (UInt, Float)
        where U: AccelerateBuffer, U.Element == Float
    {
        let found = position(in: vector) { abs($0) > abs($1) }
        return (found.0, abs(found.1))
    }

    public static func normalize(_ vector: some AccelerateBuffer<Float>) -> [Float] {
        var result = [Float](repeating: 0, count: vector.count)
        _ = normalize(vector, result: &result)
        return result
    }

    public static func normalize(
        _ vector: some AccelerateBuffer<Float>, result: inout some AccelerateMutableBuffer<Float>
    ) -> (mean: Float, stdDev: Float) {
        let average = mean(vector)
        let spread = deviation(vector, from: average)
        writeValues(&result, from: vector) { ($0 - average) / spread }
        return (average, spread)
    }

    public static func standardDeviation(_ vector: some AccelerateMutableBuffer<Float>) -> Float {
        deviation(vector, from: mean(vector))
    }

    private static func deviation(_ vector: some AccelerateBuffer<Float>, from average: Float) -> Float {
        vector.withUnsafeBufferPointer { values in
            let total = values.reduce(0) { $0 + ($1 - average) * ($1 - average) }
            return (total / Float(values.count)).squareRoot()
        }
    }

    public static func distanceSquared<U, V>(_ pointA: U, _ pointB: V) -> Float
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float, V.Element == Float
    {
        precondition(pointA.count == pointB.count)
        return pointA.withUnsafeBufferPointer { first in
            pointB.withUnsafeBufferPointer { second in
                var total: Float = 0
                for index in first.indices {
                    total += (first[index] - second[index]) * (first[index] - second[index])
                }
                return total
            }
        }
    }

    public static func countZeroCrossings<U>(_ vector: U) -> UInt where U: AccelerateBuffer, U.Element == Float {
        vector.withUnsafeBufferPointer { values in
            var crossings: UInt = 0
            for index in values.indices.dropFirst() where values[index].sign != values[index - 1].sign {
                crossings += 1
            }
            return crossings
        }
    }

    public static func hypot<U, V>(_ x: U, _ y: V) -> [Float]
        where U: AccelerateBuffer, V: AccelerateBuffer, U.Element == Float, V.Element == Float
    {
        var result = [Float](repeating: 0, count: x.count)
        hypot(x, y, result: &result)
        return result
    }

    public static func hypot<T, U, V>(_ x: T, _ y: U, result: inout V)
        where T: AccelerateBuffer, U: AccelerateBuffer, V: AccelerateMutableBuffer, T.Element == Float,
            U.Element == Float, V.Element == Float
    {
        writeValues(&result, from: x, y) { Foundation.hypot($0, $1) }
    }

    public static func hypot<R, S, T, U>(x0: R, x1: S, y0: T, y1: U) -> [Float]
        where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, R.Element == Float,
            S.Element == Float, T.Element == Float, U.Element == Float
    {
        var result = [Float](repeating: 0, count: x0.count)
        hypot(x0: x0, x1: x1, y0: y0, y1: y1, result: &result)
        return result
    }

    public static func hypot<R, S, T, U, V>(x0: R, x1: S, y0: T, y1: U, result: inout V)
        where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer,
            V: AccelerateMutableBuffer, R.Element == Float, S.Element == Float, T.Element == Float,
            U.Element == Float, V.Element == Float
    {
        writeValues(&result, from: x0, x1, y0, y1) { Foundation.hypot($0 - $1, $2 - $3) }
    }
}
