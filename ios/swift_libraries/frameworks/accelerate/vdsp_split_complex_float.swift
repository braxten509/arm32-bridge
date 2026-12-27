// Works on complex numbers kept as two lists, for Float values
//
// Used by games that process audio or other lists of numbers.
// Uses Plain Swift loops, one value at a time.
//
// Main parts, in order: making them, sizes and angles, products and sums.

import Foundation
@_exported import Accelerate

extension DSPSplitComplex {
    @available(
        *, deprecated,
        message: "Use withUnsafeMutableBufferPointer and DSPSplitComplex(realp:imagp:) instead."
    )
    public init(
        fromInputArray inputArray: [Float], realParts: inout [Float], imaginaryParts: inout [Float]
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
        // A C DSPSplitComplex holds raw pointers with no deinit, so back it with
        // storage independent of the caller's Swift arrays to prevent dangling pointers.
        let capacity = max(pairs, 1)
        let realStorage = UnsafeMutablePointer<Float>.allocate(capacity: capacity)
        let imaginaryStorage = UnsafeMutablePointer<Float>.allocate(capacity: capacity)
        realStorage.initialize(repeating: 0, count: capacity)
        imaginaryStorage.initialize(repeating: 0, count: capacity)
        for index in 0..<pairs {
            realStorage[index] = inputArray[2 * index]
            imaginaryStorage[index] = inputArray[2 * index + 1]
        }
        self.init(realp: realStorage, imagp: imaginaryStorage)
    }
}

extension Array where Element == Float {
    public init(fromSplitComplex splitComplex: DSPSplitComplex, scale: Float, count: Int) {
        self = (0..<count).map { index in
            let part = index % 2 == 0 ? splitComplex.realp : splitComplex.imagp
            return part[index / 2] * scale
        }
    }
}

extension vDSP {
    public static func convert(
        splitComplexVector: DSPSplitComplex, toInterleavedComplexVector interleavedComplexVector: inout [DSPComplex]
    ) {
        for index in interleavedComplexVector.indices {
            interleavedComplexVector[index] = DSPComplex(
                real: splitComplexVector.realp[index], imag: splitComplexVector.imagp[index])
        }
    }

    public static func convert(
        interleavedComplexVector: [DSPComplex], toSplitComplexVector splitComplexVector: inout DSPSplitComplex
    ) {
        for index in interleavedComplexVector.indices {
            splitComplexVector.realp[index] = interleavedComplexVector[index].real
            splitComplexVector.imagp[index] = interleavedComplexVector[index].imag
        }
    }

    public static func squareMagnitudes<V>(_ splitComplex: DSPSplitComplex, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Float {
        number(&result) { index, _ in
            let real = splitComplex.realp[index]
            let imaginary = splitComplex.imagp[index]
            return real * real + imaginary * imaginary
        }
    }

    public static func absolute<V>(_ vector: DSPSplitComplex, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Float {
        number(&result) { index, _ in
            let real = vector.realp[index]
            let imaginary = vector.imagp[index]
            return Foundation.hypot(real, imaginary)
        }
    }

    public static func phase<V>(_ splitComplex: DSPSplitComplex, result: inout V)
    where V: AccelerateMutableBuffer, V.Element == Float {
        number(&result) { index, _ in
            let real = splitComplex.realp[index]
            let imaginary = splitComplex.imagp[index]
            return atan2(imaginary, real)
        }
    }

    public static func conjugate(_ splitComplex: DSPSplitComplex, count: Int, result: inout DSPSplitComplex) {
        for index in 0..<count {
            result.realp[index] = splitComplex.realp[index]
            result.imagp[index] = -splitComplex.imagp[index]
        }
    }

    public static func multiply<U>(_ splitComplex: DSPSplitComplex, by vector: U, result: inout DSPSplitComplex)
    where U: AccelerateBuffer, U.Element == Float {
        vector.withUnsafeBufferPointer { factors in
            for index in factors.indices {
                result.realp[index] = splitComplex.realp[index] * factors[index]
                result.imagp[index] = splitComplex.imagp[index] * factors[index]
            }
        }
    }

    public static func multiply(
        _ splitComplexA: DSPSplitComplex, by splitComplexB: DSPSplitComplex, count: Int, useConjugate: Bool,
        result: inout DSPSplitComplex
    ) {
        let sign: Float = useConjugate ? -1 : 1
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
        _ splitComplexA: DSPSplitComplex, to splitComplexB: DSPSplitComplex, count: Int, result: inout DSPSplitComplex
    ) {
        for index in 0..<count {
            result.realp[index] = splitComplexA.realp[index] + splitComplexB.realp[index]
            result.imagp[index] = splitComplexA.imagp[index] + splitComplexB.imagp[index]
        }
    }
}
