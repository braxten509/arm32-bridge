// Filters lists of Double values: convolution, decimation, polynomials and integrals.
//
// Used by games that process audio or other lists of numbers.
// Uses plain Swift loops over the buffers.
//
// Main parts, in order: convolution, decimation and sliding sums, two pole filter, polynomials, integration.

import Foundation
@_exported import Accelerate

extension vDSP {
    public static func convolve<T, U>(_ vector: T, withKernel kernel: U) -> [Double]
        where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: max(vector.count - kernel.count, 0))
        convolve(vector, withKernel: kernel, result: &result)
        return result
    }

    public static func convolve<T, U, V>(_ vector: T, withKernel kernel: U, result: inout V)
        where T: AccelerateBuffer, U: AccelerateBuffer, V: AccelerateMutableBuffer, T.Element == Double,
            U.Element == Double, V.Element == Double
    {
        precondition(vector.count >= result.count + kernel.count - 1, "The source is too short.")
        vector.withUnsafeBufferPointer { source in
            kernel.withUnsafeBufferPointer { factors in
                number(&result) { index, _ in
                    var total: Double = 0
                    for step in 0..<factors.count { total += source[index + step] * factors[kernel.count - 1 - step] }
                    return total
                }
            }
        }
    }

    public static func correlate<T, U>(_ vector: T, withKernel kernel: U) -> [Double]
        where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: max(vector.count - kernel.count, 0))
        correlate(vector, withKernel: kernel, result: &result)
        return result
    }

    public static func correlate<T, U, V>(_ vector: T, withKernel kernel: U, result: inout V)
        where T: AccelerateBuffer, U: AccelerateBuffer, V: AccelerateMutableBuffer, T.Element == Double,
            U.Element == Double, V.Element == Double
    {
        precondition(vector.count >= result.count + kernel.count - 1, "The source is too short.")
        vector.withUnsafeBufferPointer { source in
            kernel.withUnsafeBufferPointer { factors in
                number(&result) { index, _ in
                    var total: Double = 0
                    for step in 0..<factors.count { total += source[index + step] * factors[step] }
                    return total
                }
            }
        }
    }

    public static func convolve<T, U>(
        _ vector: T, rowCount: Int, columnCount: Int, with3x3Kernel kernel: U
    ) -> [Double]
        where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        convolve(vector, rowCount: rowCount, columnCount: columnCount, with3x3Kernel: kernel, result: &result)
        return result
    }

    public static func convolve<T, U, V>(
        _ vector: T, rowCount: Int, columnCount: Int, with3x3Kernel kernel: U, result: inout V
    )
        where T: AccelerateBuffer, U: AccelerateBuffer, V: AccelerateMutableBuffer, T.Element == Double,
            U.Element == Double, V.Element == Double
    {
        convolve(
            vector, rowCount: rowCount, columnCount: columnCount, withKernel: kernel,
            kernelRowCount: 3, kernelColumnCount: 3, result: &result)
    }

    public static func convolve<T, U>(
        _ vector: T, rowCount: Int, columnCount: Int, with5x5Kernel kernel: U
    ) -> [Double]
        where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        convolve(vector, rowCount: rowCount, columnCount: columnCount, with5x5Kernel: kernel, result: &result)
        return result
    }

    public static func convolve<T, U, V>(
        _ vector: T, rowCount: Int, columnCount: Int, with5x5Kernel kernel: U, result: inout V
    )
        where T: AccelerateBuffer, U: AccelerateBuffer, V: AccelerateMutableBuffer, T.Element == Double,
            U.Element == Double, V.Element == Double
    {
        convolve(
            vector, rowCount: rowCount, columnCount: columnCount, withKernel: kernel,
            kernelRowCount: 5, kernelColumnCount: 5, result: &result)
    }

    public static func convolve<T, U>(
        _ vector: T, rowCount: Int, columnCount: Int, withKernel kernel: U, kernelRowCount: Int,
        kernelColumnCount: Int
    ) -> [Double]
        where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        convolve(
            vector, rowCount: rowCount, columnCount: columnCount, withKernel: kernel,
            kernelRowCount: kernelRowCount, kernelColumnCount: kernelColumnCount, result: &result)
        return result
    }

    public static func convolve<T, U, V>(
        _ vector: T, rowCount: Int, columnCount: Int, withKernel kernel: U, kernelRowCount: Int,
        kernelColumnCount: Int, result: inout V
    )
        where T: AccelerateBuffer, U: AccelerateBuffer, V: AccelerateMutableBuffer, T.Element == Double,
            U.Element == Double, V.Element == Double
    {
        vector.withUnsafeBufferPointer { source in
            kernel.withUnsafeBufferPointer { factors in
                result.withUnsafeMutableBufferPointer { output in
                    convolvePicture(
                        source, rowCount, columnCount, factors, kernelRowCount, kernelColumnCount, output)
                }
            }
        }
    }

    public static func downsample<T, U>(_ source: U, decimationFactor: Int, filter: T) -> [Double]
        where T: AccelerateBuffer, U: AccelerateBuffer, T.Element == Double, U.Element == Double
    {
        var result = [Double](repeating: 0, count: max((source.count - filter.count) / decimationFactor + 1, 0))
        downsample(source, decimationFactor: decimationFactor, filter: filter, result: &result)
        return result
    }

    public static func downsample<T, U, V>(_ source: U, decimationFactor: Int, filter: T, result: inout V)
        where T: AccelerateBuffer, U: AccelerateBuffer, V: AccelerateMutableBuffer, T.Element == Double,
            U.Element == Double, V.Element == Double
    {
        source.withUnsafeBufferPointer { values in
            filter.withUnsafeBufferPointer { factors in
                number(&result) { index, _ in
                    var total: Double = 0
                    for step in 0..<factors.count {
                        total += values[index * decimationFactor + step] * factors[step]
                    }
                    return total
                }
            }
        }
    }

    public static func slidingWindowSum<U>(_ vector: U, usingWindowLength windowLength: Int) -> [Double]
        where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count - windowLength + 1)
        slidingWindowSum(vector, usingWindowLength: windowLength, result: &result)
        return result
    }

    public static func slidingWindowSum<U, V>(_ vector: U, usingWindowLength windowLength: Int, result: inout V)
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        precondition(vector.count == result.count + windowLength - 1)
        vector.withUnsafeBufferPointer { values in
            var total: Double = 0
            for index in 0..<windowLength - 1 { total += values[index] }
            number(&result) { index, _ in
                total += values[index + windowLength - 1]
                defer { total -= values[index] }
                return total
            }
        }
    }

    public static func twoPoleTwoZeroFilter<U>(
        _ source: U, coefficients: (Double, Double, Double, Double, Double)
    ) -> [Double]
        where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: source.count)
        twoPoleTwoZeroFilter(source, coefficients: coefficients, result: &result)
        return result
    }

    public static func twoPoleTwoZeroFilter<U, V>(
        _ source: U, coefficients: (Double, Double, Double, Double, Double), result: inout V
    )
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        precondition(source.count == result.count)
        let (b0, b1, b2, a1, a2) = coefficients
        source.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                // The first two outputs are the filter's starting state, as they are given.
                for position in input.indices.dropFirst(2) {
                    let fed = input[position] * b0 + input[position - 1] * b1 + input[position - 2] * b2
                    output[position] = fed - output[position - 1] * a1 - output[position - 2] * a2
                }
            }
        }
    }

    public static func evaluatePolynomial<U>(
        usingCoefficients coefficients: [Double], withVariables variables: U
    ) -> [Double]
        where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: variables.count)
        evaluatePolynomial(usingCoefficients: coefficients, withVariables: variables, result: &result)
        return result
    }

    public static func evaluatePolynomial<U, V>(
        usingCoefficients coefficients: [Double], withVariables variables: U, result: inout V
    )
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        precondition(!coefficients.isEmpty, "A polynomial needs a coefficient.")
        writeValues(&result, from: variables) { x in coefficients.reduce(0) { $0 * x + $1 } }
    }

    public static func integrate<U>(_ vector: U, using rule: vDSP.IntegrationRule, stepSize: Double = 1) -> [Double]
        where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: vector.count)
        integrate(vector, using: rule, stepSize: stepSize, result: &result)
        return result
    }

    public static func integrate<U, V>(
        _ vector: U, using rule: vDSP.IntegrationRule, stepSize: Double = 1, result: inout V
    )
        where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        vector.withUnsafeBufferPointer { values in
            result.withUnsafeMutableBufferPointer { output in
                let count = min(values.count, output.count)
                guard count > 0 else { return }
                output[0] = 0
                for position in 1..<max(count, 1) {
                    switch rule {
                    case .runningSum: output[position] = output[position - 1] + stepSize * values[position]
                    case .trapezoidal:
                        output[position] =
                            output[position - 1] + stepSize * (values[position - 1] + values[position]) / 2
                    case .simpson where position == 1:
                        output[position] = stepSize * (values[0] + values[1]) / 2
                    case .simpson:
                        let area = values[position - 2] + 4 * values[position - 1] + values[position]
                        output[position] = output[position - 2] + stepSize * area / 3
                    }
                }
            }
        }
    }
}
