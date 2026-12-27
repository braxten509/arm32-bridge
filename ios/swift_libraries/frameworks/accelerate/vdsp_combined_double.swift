// Does two or three arithmetic steps on whole lists at once, for Double values.
//
// Used by games that process audio or other lists of numbers.
// Uses plain Swift loops, which the compiler turns into vector instructions.
//
// Main parts, in order: pairs with a third value, two pairs.

@_exported import Accelerate

extension vDSP {
    public static func multiply<T, U>(addition: (a: T, b: U), _ scalar: Double) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: addition.a.count)
        multiply(addition: addition, scalar, result: &result)
        return result
    }

    public static func multiply<T, U, Output>(addition: (a: T, b: U), _ scalar: Double, result: inout Output)
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: addition.a, addition.b) { first, second in
            (first + second) * scalar
        }
    }

    public static func multiply<S, T, U>(addition: (a: S, b: T), _ vector: U) -> [Double]
    where S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, S.Element == Double,
        T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: addition.a.count)
        multiply(addition: addition, vector, result: &result)
        return result
    }

    public static func multiply<S, T, U, Output>(addition: (a: S, b: T), _ vector: U, result: inout Output)
    where S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer,
        S.Element == Double, T.Element == Double, U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: addition.a, addition.b, vector) { first, second, third in
            (first + second) * third
        }
    }

    public static func multiply<T, U>(subtraction: (a: T, b: U), _ scalar: Double) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: subtraction.a.count)
        multiply(subtraction: subtraction, scalar, result: &result)
        return result
    }

    public static func multiply<T, U, Output>(subtraction: (a: T, b: U), _ scalar: Double, result: inout Output)
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: subtraction.a, subtraction.b) { first, second in
            (first - second) * scalar
        }
    }

    public static func multiply<S, T, U>(subtraction: (a: S, b: T), _ vector: U) -> [Double]
    where S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, S.Element == Double,
        T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: subtraction.a.count)
        multiply(subtraction: subtraction, vector, result: &result)
        return result
    }

    public static func multiply<S, T, U, Output>(subtraction: (a: S, b: T), _ vector: U, result: inout Output)
    where S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer,
        S.Element == Double, T.Element == Double, U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: subtraction.a, subtraction.b, vector) { first, second, third in
            (first - second) * third
        }
    }

    public static func add<T, U>(multiplication: (a: T, b: U), _ scalar: Double) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: multiplication.a.count)
        add(multiplication: multiplication, scalar, result: &result)
        return result
    }

    public static func add<T, U, Output>(multiplication: (a: T, b: U), _ scalar: Double, result: inout Output)
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: multiplication.a, multiplication.b) { first, second in
            (first * second) + scalar
        }
    }

    public static func add<S, T, U>(multiplication: (a: S, b: T), _ vector: U) -> [Double]
    where S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, S.Element == Double,
        T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: multiplication.a.count)
        add(multiplication: multiplication, vector, result: &result)
        return result
    }

    public static func add<S, T, U, Output>(multiplication: (a: S, b: T), _ vector: U, result: inout Output)
    where S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer,
        S.Element == Double, T.Element == Double, U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: multiplication.a, multiplication.b, vector) { first, second, third in
            (first * second) + third
        }
    }

    public static func add<U>(multiplication: (a: U, b: Double), _ scalar: Double) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: multiplication.a.count)
        add(multiplication: multiplication, scalar, result: &result)
        return result
    }

    public static func add<U, Output>(multiplication: (a: U, b: Double), _ scalar: Double, result: inout Output)
    where U: AccelerateBuffer, Output: AccelerateMutableBuffer, U.Element == Double,
        Output.Element == Double
    {
        writeValues(&result, from: multiplication.a) { value in value * multiplication.b + scalar }
    }

    public static func add<T, U>(multiplication: (a: T, b: Double), _ vector: U) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: multiplication.a.count)
        add(multiplication: multiplication, vector, result: &result)
        return result
    }

    public static func add<T, U, Output>(multiplication: (a: T, b: Double), _ vector: U, result: inout Output)
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: multiplication.a, vector) { value, other in
            value * multiplication.b + other
        }
    }

    public static func subtract<S, T, U>(multiplication: (a: T, b: U), _ vector: S) -> [Double]
    where S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, S.Element == Double,
        T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        subtract(multiplication: multiplication, vector, result: &result)
        return result
    }

    public static func subtract<S, T, U, Output>(multiplication: (a: T, b: U), _ vector: S, result: inout Output)
    where S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer,
        S.Element == Double, T.Element == Double, U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: multiplication.a, multiplication.b, vector) { first, second, third in
            first * second - third
        }
    }

    public static func subtract<T, U>(multiplication: (a: U, b: Double), _ vector: T) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        subtract(multiplication: multiplication, vector, result: &result)
        return result
    }

    public static func subtract<T, U, Output>(multiplication: (a: U, b: Double), _ vector: T, result: inout Output)
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: multiplication.a, vector) { value, other in
            value * multiplication.b - other
        }
    }

    public static func add<T, U>(
        multiplication multiplicationAB: (a: T, b: Double),
        multiplication multiplicationCD: (c: U, d: Double)
    ) -> [Double]
    where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: multiplicationAB.a.count)
        add(multiplication: multiplicationAB, multiplication: multiplicationCD, result: &result)
        return result
    }

    public static func add<T, U, Output>(
        multiplication multiplicationAB: (a: T, b: Double),
        multiplication multiplicationCD: (c: U, d: Double),
        result: inout Output
    )
    where T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: multiplicationAB.a, multiplicationCD.c) { first, third in
            first * multiplicationAB.b + third * multiplicationCD.d
        }
    }

    public static func add<R, S, T, U>(
        multiplication multiplicationAB: (a: R, b: S),
        multiplication multiplicationCD: (c: T, d: U)
    ) -> [Double]
    where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer,
        R.Element == Double, S.Element == Double, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: multiplicationAB.a.count)
        add(multiplication: multiplicationAB, multiplication: multiplicationCD, result: &result)
        return result
    }

    public static func add<R, S, T, U, Output>(
        multiplication multiplicationAB: (a: R, b: S),
        multiplication multiplicationCD: (c: T, d: U),
        result: inout Output
    )
    where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer,
        Output: AccelerateMutableBuffer, R.Element == Double, S.Element == Double, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: multiplicationAB.a, multiplicationAB.b, multiplicationCD.c, multiplicationCD.d) {
            first, second, third, fourth in
            first * second + third * fourth
        }
    }

    public static func subtract<R, S, T, U>(
        multiplication multiplicationAB: (a: T, b: U),
        multiplication multiplicationCD: (c: R, d: S)
    ) -> [Double]
    where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer,
        R.Element == Double, S.Element == Double, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: multiplicationAB.a.count)
        subtract(multiplication: multiplicationAB, multiplication: multiplicationCD, result: &result)
        return result
    }

    public static func subtract<R, S, T, U, Output>(
        multiplication multiplicationAB: (a: T, b: U),
        multiplication multiplicationCD: (c: R, d: S),
        result: inout Output
    )
    where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer,
        Output: AccelerateMutableBuffer, R.Element == Double, S.Element == Double, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: multiplicationAB.a, multiplicationAB.b, multiplicationCD.c, multiplicationCD.d) {
            first, second, third, fourth in
            first * second - third * fourth
        }
    }

    public static func multiply<R, S, T, U>(
        subtraction subtractionAB: (a: R, b: S),
        subtraction subtractionCD: (c: T, d: U)
    ) -> [Double]
    where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer,
        R.Element == Double, S.Element == Double, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: subtractionAB.a.count)
        multiply(subtraction: subtractionAB, subtraction: subtractionCD, result: &result)
        return result
    }

    public static func multiply<R, S, T, U, Output>(
        subtraction subtractionAB: (a: R, b: S),
        subtraction subtractionCD: (c: T, d: U),
        result: inout Output
    )
    where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer,
        Output: AccelerateMutableBuffer, R.Element == Double, S.Element == Double, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: subtractionAB.a, subtractionAB.b, subtractionCD.c, subtractionCD.d) {
            first, second, third, fourth in
            (first - second) * (third - fourth)
        }
    }

    public static func multiply<S, T, U>(
        addition additionAB: (a: S, b: T),
        addition additionCD: (c: U, d: U)
    ) -> [Double]
    where S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, S.Element == Double,
        T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: additionAB.a.count)
        multiply(addition: additionAB, addition: additionCD, result: &result)
        return result
    }

    public static func multiply<S, T, U, Output>(
        addition additionAB: (a: S, b: T),
        addition additionCD: (c: U, d: U),
        result: inout Output
    )
    where S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer, Output: AccelerateMutableBuffer,
        S.Element == Double, T.Element == Double, U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: additionAB.a, additionAB.b, additionCD.c, additionCD.d) {
            first, second, third, fourth in
            (first + second) * (third + fourth)
        }
    }

    public static func multiply<R, S, T, U>(addition: (a: R, b: S), subtraction: (c: T, d: U)) -> [Double]
    where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer,
        R.Element == Double, S.Element == Double, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: addition.a.count)
        multiply(addition: addition, subtraction: subtraction, result: &result)
        return result
    }

    public static func multiply<R, S, T, U, Output>(
        addition: (a: R, b: S),
        subtraction: (c: T, d: U),
        result: inout Output
    )
    where R: AccelerateBuffer, S: AccelerateBuffer, T: AccelerateBuffer, U: AccelerateBuffer,
        Output: AccelerateMutableBuffer, R.Element == Double, S.Element == Double, T.Element == Double,
        U.Element == Double, Output.Element == Double
    {
        writeValues(&result, from: addition.a, addition.b, subtraction.c, subtraction.d) {
            first, second, third, fourth in
            (first + second) * (third - fourth)
        }
    }
}
