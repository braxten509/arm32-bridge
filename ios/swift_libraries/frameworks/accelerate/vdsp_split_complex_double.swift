// Works on complex numbers kept as two lists, for Double values
//
// Used by games that process audio or other lists of numbers.
// Uses Plain Swift loops, one value at a time.
//
// Main parts, in order: making them, sizes and angles, products and sums.

import Foundation
@_exported import Accelerate

extension DSPDoubleSplitComplex {
    @available(
        *, deprecated,
        message: "Use withUnsafeMutableBufferPointer and DSPDoubleSplitComplex(realp:imagp:) instead."
    )
    public init(
        fromInputArray inputArray: [Double], realParts: inout [Double], imaginaryParts: inout [Double]
    ) {
        let pairs = inputArray.count / 2
        precondition(realParts.count >= pairs && imaginaryParts.count >= pairs)
        realParts.withUnsafeMutableBufferPointer { real in
            imaginaryParts.withUnsafeMutableBufferPointer { imaginary in
                for index in 0..<pairs {
                    real[index] = inputArray[2 * index]
                    imaginary[index] = inputArray[2 * index + 1]
                }
            }
        }
        // A C DSPDoubleSplitComplex holds raw pointers with no deinit, so back it with
        // storage independent of the caller's Swift arrays to prevent dangling pointers.
        let capacity = max(pairs, 1)
        let realStorage = UnsafeMutablePointer<Double>.allocate(capacity: capacity)
        let imaginaryStorage = UnsafeMutablePointer<Double>.allocate(capacity: capacity)
        realStorage.initialize(repeating: 0, count: capacity)
        imaginaryStorage.initialize(repeating: 0, count: capacity)
        for index in 0..<pairs {
            realStorage[index] = inputArray[2 * index]
            imaginaryStorage[index] = inputArray[2 * index + 1]
        }
        self.init(realp: realStorage, imagp: imaginaryStorage)
    }
}

extension Array where Element == Double {
    public init(fromSplitComplex splitComplex: DSPDoubleSplitComplex, scale: Double, count: Int) {
        self = (0..<count).map { index in
            let part = index % 2 == 0 ? splitComplex.realp : splitComplex.imagp
            return part[index / 2] * scale
        }
    }
}

extension vDSP {
    public static func convert(
        splitComplexVector: DSPDoubleSplitComplex,
        toInterleavedComplexVector interleavedComplexVector: inout [DSPDoubleComplex]
    ) {
        for index in interleavedComplexVector.indices {
            interleavedComplexVector[index] = DSPDoubleComplex(
                real: splitComplexVector.realp[index], imag: splitComplexVector.imagp[index])
        }
    }

    public static func convert(
        interleavedComplexVector: [DSPDoubleComplex],
        toSplitComplexVector splitComplexVector: inout DSPDoubleSplitComplex
    ) {
        for index in interleavedComplexVector.indices {
            splitComplexVector.realp[index] = interleavedComplexVector[index].real
            splitComplexVector.imagp[index] = interleavedComplexVector[index].imag
        }
    }

    public static func squareMagnitudes<V>(_ splitComplex: DSPDoubleSplitComplex, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Double {
        number(&result) { index, _ in
            let real = splitComplex.realp[index]
            let imaginary = splitComplex.imagp[index]
            return real * real + imaginary * imaginary
        }
    }

    public static func absolute<V>(_ vector: DSPDoubleSplitComplex, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Double {
        number(&result) { index, _ in
            let real = vector.realp[index]
            let imaginary = vector.imagp[index]
            return Foundation.hypot(real, imaginary)
        }
    }

    public static func phase<V>(_ splitComplex: DSPDoubleSplitComplex, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Double {
        number(&result) { index, _ in
            let real = splitComplex.realp[index]
            let imaginary = splitComplex.imagp[index]
            return atan2(imaginary, real)
        }
    }

    public static func conjugate(
        _ splitComplex: DSPDoubleSplitComplex, count: Int, result: inout DSPDoubleSplitComplex
    ) {
        for index in 0..<count {
            result.realp[index] = splitComplex.realp[index]
            result.imagp[index] = -splitComplex.imagp[index]
        }
    }

    public static func multiply<U>(
        _ splitComplex: DSPDoubleSplitComplex, by vector: U, result: inout DSPDoubleSplitComplex
    )
    where U: AccelerateBuffer, U.Element == Double {
        vector.withUnsafeBufferPointer { factors in
            for index in factors.indices {
                result.realp[index] = splitComplex.realp[index] * factors[index]
                result.imagp[index] = splitComplex.imagp[index] * factors[index]
            }
        }
    }

    public static func multiply(
        _ splitComplexA: DSPDoubleSplitComplex, by splitComplexB: DSPDoubleSplitComplex, count: Int, useConjugate: Bool,
        result: inout DSPDoubleSplitComplex
    ) {
        let sign: Double = useConjugate ? -1 : 1
        for index in 0..<count {
            let real = splitComplexA.realp[index]
            let imaginary = sign * splitComplexA.imagp[index]
            let otherReal = splitComplexB.realp[index]
            let otherImaginary = splitComplexB.imagp[index]
            result.realp[index] = real * otherReal - imaginary * otherImaginary
            result.imagp[index] = real * otherImaginary + imaginary * otherReal
        }
    }

    public static func add(
        _ splitComplexA: DSPDoubleSplitComplex, to splitComplexB: DSPDoubleSplitComplex, count: Int,
        result: inout DSPDoubleSplitComplex
    ) {
        for index in 0..<count {
            result.realp[index] = splitComplexA.realp[index] + splitComplexB.realp[index]
            result.imagp[index] = splitComplexA.imagp[index] + splitComplexB.imagp[index]
        }
    }
}
