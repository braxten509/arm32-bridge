// Facts about lists of Double values: sums, spread, distances.
//
// Used by games that process audio or other lists of numbers.
// Uses plain Swift loops over the buffers.
//
// Main parts, in order: sums, spread, distances.

import Foundation
@_exported import Accelerate

extension vDSP {
    public static func sumAndSumOfSquares<U>(_ vector: U) -> (elementsSum: Double, squaresSum: Double)
        where U: AccelerateBuffer, U.Element == Double
    {
        (sum(vector), sumOfSquares(vector))
    }

    public static func sumOfMagnitudes<U>(_ vector: U) -> Double where U: AccelerateBuffer, U.Element == Double {
        reduceValues(vector, 0) { $0 + abs($1) }
    }

    public static func indexOfMaximumMagnitude<U>(_ vector: U) -> (UInt, Double)
        where U: AccelerateBuffer, U.Element == Double
    {
        let found = position(in: vector) { abs($0) > abs($1) }
        return (found.0, abs(found.1))
    }

    public static func normalize(_ vector: some AccelerateBuffer<Double>) -> [Double] {
        var result = [Double](repeating: 0, count: vector.count)
        _ = normalize(vector, result: &result)
        return result
    }

    public static func normalize(
        _ vector: some AccelerateBuffer<Double>, result: inout some AccelerateMutableBuffer<Double>
    ) -> (mean: Double, stdDev: Double) {
        let average = mean(vector)
        let spread = deviation(vector, from: average)
        writeValues(&result, from: vector) { ($0 - average) / spread }
        return (average, spread)
    }

    public static func standardDeviation(_ vector: some AccelerateMutableBuffer<Double>) -> Double {
        deviation(vector, from: mean(vector))
    }

    private static func deviation(_ vector: some AccelerateBuffer<Double>, from average: Double) -> Double {
        vector.withUnsafeBufferPointer { values in
            let total = values.reduce(0) { $0 + ($1 - average) * ($1 - average) }
            return (total / Double(values.count)).squareRoot()
        }
    }

    public static func distanceSquared<U, V>(_ pointA: U, _ pointB: V) -> Double
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        precondition(pointA.count == pointB.count)
        return pointA.withUnsafeBufferPointer { first in
            pointB.withUnsafeBufferPointer { second in
                var total: Double = 0
                for index in first.indices {
                    total += (first[index] - second[index]) * (first[index] - second[index])
                }
                return total
            }
        }
    }

    public static func countZeroCrossings<U>(_ vector: U) -> UInt where U: AccelerateBuffer, U.Element == Double {
        vector.withUnsafeBufferPointer { values in
            var crossings: UInt = 0
            for index in values.indices.dropFirst() where values[index].sign != values[index - 1].sign {
                crossings += 1
            }
            return crossings
        }
    }

    public static func hypot<U, V>(_ x: U, _ y: V) -> [Double]
        where U: AccelerateBuffer, V: AccelerateBuffer, U.Element == Double, V.Element == Double
    {
        var result = [Double](repeating: 0, count: x.count)
        hypot(x, y, result: &result)
        return result
    }

    public static func hypot<T, U, V>(_ x: T, _ y: U, result: inout V)
        where T: AccelerateBuffer, U: AccelerateBuffer, V: AccelerateMutableBuffer, T.Element == Double,
            U.Element == Double, V.Element == Double
    {
        writeValues(&result, from: x, y) { Foundation.hypot($0, $1) }
    }

    public static func hypot<R, S, T, U>(x0: R, x1: S, y0: T, y1: U) -> [Double]
        where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, R.Element == Double,
            S.Element == Double, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: x0.count)
        hypot(x0: x0, x1: x1, y0: y0, y1: y1, result: &result)
        return result
    }

    public static func hypot<R, S, T, U, V>(x0: R, x1: S, y0: T, y1: U, result: inout V)
        where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer,
            V: AccelerateMutableBuffer, R.Element == Double, S.Element == Double, T.Element == Double,
            U.Element == Double, V.Element == Double
    {
        writeValues(&result, from: x0, x1, y0, y1) { Foundation.hypot($0 - $1, $2 - $3) }
    }
}
