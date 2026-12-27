// Sums up a list of numbers into one, for Double values.
//
// Used by games that process audio or other lists of numbers.
// Uses plain Swift loops, which the compiler turns into vector instructions.
//
// Main parts, in order: totals, means, places, dot product.

@_exported import Accelerate

extension vDSP {
    public static func sum<U>(_ vector: U) -> Double
    where U: AccelerateBuffer, U.Element == Double
    {
        reduceValues(vector, 0) { $0 + $1 }
    }

    public static func sumOfSquares<U>(_ vector: U) -> Double
    where U: AccelerateBuffer, U.Element == Double
    {
        reduceValues(vector, 0) { $0 + $1 * $1 }
    }

    public static func maximum<U>(_ vector: U) -> Double
    where U: AccelerateBuffer, U.Element == Double
    {
        reduceValues(vector, -Double.infinity) { Swift.max($0, $1) }
    }

    public static func minimum<U>(_ vector: U) -> Double
    where U: AccelerateBuffer, U.Element == Double
    {
        reduceValues(vector, Double.infinity) { Swift.min($0, $1) }
    }

    public static func maximumMagnitude<U>(_ vector: U) -> Double
    where U: AccelerateBuffer, U.Element == Double
    {
        reduceValues(vector, 0) { Swift.max($0, abs($1)) }
    }

    public static func mean<U>(_ vector: U) -> Double
    where U: AccelerateBuffer, U.Element == Double
    {
        sum(vector) / Double(vector.count)
    }

    public static func meanSquare<U>(_ vector: U) -> Double
    where U: AccelerateBuffer, U.Element == Double
    {
        sumOfSquares(vector) / Double(vector.count)
    }

    public static func meanMagnitude<U>(_ vector: U) -> Double
    where U: AccelerateBuffer, U.Element == Double
    {
        reduceValues(vector, 0) { $0 + abs($1) } / Double(vector.count)
    }

    public static func rootMeanSquare<U>(_ vector: U) -> Double
    where U: AccelerateBuffer, U.Element == Double
    {
        meanSquare(vector).squareRoot()
    }

    public static func indexOfMaximum<U>(_ vector: U) -> (UInt, Double)
    where U: AccelerateBuffer, U.Element == Double
    {
        position(in: vector) { $0 > $1 }
    }

    public static func indexOfMinimum<U>(_ vector: U) -> (UInt, Double)
    where U: AccelerateBuffer, U.Element == Double
    {
        position(in: vector) { $0 < $1 }
    }

    public static func dot<T, U>(_ vectorA: T, _ vectorB: U) -> Double
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        vectorA.withUnsafeBufferPointer { left in
            vectorB.withUnsafeBufferPointer { right in
                var total: Double = 0
                for index in 0..<Swift.min(left.count, right.count) {
                    total += left[index] * right[index]
                }
                return total
            }
        }
    }
}
