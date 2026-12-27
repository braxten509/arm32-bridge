// Adds, subtracts, multiplies and divides whole lists of numbers, for Double values.
//
// Used by games that process audio or other lists of numbers.
// Uses plain Swift loops, which the compiler turns into vector instructions.
//
// Main parts, in order: two inputs, one input.

@_exported import Accelerate

extension vDSP {
    public static func add<U>(_ scalar: Double, _ vector: U) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        add(scalar, vector, result: &result)
        return result
    }

    public static func add<U, Output>(_ scalar: Double, _ vector: U, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: vector) { value in scalar + value }
    }

    public static func add<T, U>(_ vectorA: T, _ vectorB: U) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: min(vectorA.count, vectorB.count))
        add(vectorA, vectorB, result: &result)
        return result
    }

    public static func add<T, U, Output>(_ vectorA: T, _ vectorB: U, result: inout Output)
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: vectorA, vectorB) { left, right in
            left + right
        }
    }

    public static func multiply<U>(_ scalar: Double, _ vector: U) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        multiply(scalar, vector, result: &result)
        return result
    }

    public static func multiply<U, Output>(_ scalar: Double, _ vector: U, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: vector) { value in scalar * value }
    }

    public static func multiply<T, U>(_ vectorA: T, _ vectorB: U) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: min(vectorA.count, vectorB.count))
        multiply(vectorA, vectorB, result: &result)
        return result
    }

    public static func multiply<T, U, Output>(_ vectorA: T, _ vectorB: U, result: inout Output)
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: vectorA, vectorB) { left, right in
            left * right
        }
    }

    public static func divide<T, U>(_ vectorA: T, _ vectorB: U) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: min(vectorA.count, vectorB.count))
        divide(vectorA, vectorB, result: &result)
        return result
    }

    public static func divide<T, U, Output>(_ vectorA: T, _ vectorB: U, result: inout Output)
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: vectorA, vectorB) { left, right in
            left / right
        }
    }

    public static func subtract<T, U>(_ vectorA: U, _ vectorB: T) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: min(vectorA.count, vectorB.count))
        subtract(vectorA, vectorB, result: &result)
        return result
    }

    public static func subtract<T, U, Output>(_ vectorA: U, _ vectorB: T, result: inout Output)
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: vectorA, vectorB) { left, right in
            left - right
        }
    }

    public static func divide<U>(_ vector: U, _ scalar: Double) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        divide(vector, scalar, result: &result)
        return result
    }

    public static func divide<U, Output>(_ vector: U, _ scalar: Double, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: vector) { value in value / scalar }
    }

    public static func divide<U>(_ scalar: Double, _ vector: U) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        divide(scalar, vector, result: &result)
        return result
    }

    public static func divide<U, Output>(_ scalar: Double, _ vector: U, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: vector) { value in scalar / value }
    }

    public static func minimum<U>(_ vectorA: U, _ vectorB: U) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: min(vectorA.count, vectorB.count))
        minimum(vectorA, vectorB, result: &result)
        return result
    }

    public static func minimum<U, Output>(_ vectorA: U, _ vectorB: U, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: vectorA, vectorB) { left, right in
            Swift.min(left, right)
        }
    }

    public static func maximum<U>(_ vectorA: U, _ vectorB: U) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: min(vectorA.count, vectorB.count))
        maximum(vectorA, vectorB, result: &result)
        return result
    }

    public static func maximum<U, Output>(_ vectorA: U, _ vectorB: U, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: vectorA, vectorB) { left, right in
            Swift.max(left, right)
        }
    }

    public static func absolute<U>(_ vector: U) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        absolute(vector, result: &result)
        return result
    }

    public static func absolute<U, Output>(_ vector: U, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: vector) { value in abs(value) }
    }

    public static func negative<U>(_ vector: U) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        negative(vector, result: &result)
        return result
    }

    public static func negative<U, Output>(_ vector: U, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: vector) { value in -value }
    }

    public static func square<U>(_ vector: U) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        square(vector, result: &result)
        return result
    }

    public static func square<U, Output>(_ vector: U, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: vector) { value in value * value }
    }
}
