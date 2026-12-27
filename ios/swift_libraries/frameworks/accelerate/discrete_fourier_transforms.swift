// Discrete Fourier transforms of any length the C library accepts.
//
// Used by games that analyse sound in block sizes that are not powers of two.
// Uses Accelerate's C transform routines.
//
// Main parts, in order: kinds of setup, the transform class, the typed transforms.

import Foundation
@_exported import Accelerate

public protocol vDSP_DiscreteFourierTransformable {
    associatedtype DiscreteFourierTransformFunctions: vDSP_DiscreteTransformLifecycleFunctions
}

public protocol vDSP_DiscreteTransformLifecycleFunctions {
    static func makeDiscreteFourierTransform(
        previous: OpaquePointer?, count: Int, direction: vDSP.FourierTransformDirection,
        transformType: vDSP.DFTTransformType) throws -> OpaquePointer
    static func destroySetup(_ setup: OpaquePointer)
}

extension Float: vDSP_DiscreteFourierTransformable {
    public typealias DiscreteFourierTransformFunctions = vDSP.DFTSinglePrecisionSplitComplexFunctions
}

extension Double: vDSP_DiscreteFourierTransformable {
    public typealias DiscreteFourierTransformFunctions = vDSP.DFTDoublePrecisionSplitComplexFunctions
}

extension DSPComplex: vDSP_DiscreteFourierTransformable {
    public typealias DiscreteFourierTransformFunctions = vDSP.DFTSinglePrecisionInterleavedFunctions
}

extension DSPDoubleComplex: vDSP_DiscreteFourierTransformable {
    public typealias DiscreteFourierTransformFunctions = vDSP.DFTDoublePrecisionInterleavedFunctions
}

extension vDSP {
    public struct DFTSinglePrecisionSplitComplexFunctions: vDSP_DiscreteTransformLifecycleFunctions {
        public static func makeDiscreteFourierTransform(
            previous: OpaquePointer? = nil, count: Int, direction: vDSP.FourierTransformDirection,
            transformType: vDSP.DFTTransformType
        ) throws -> OpaquePointer {
            let made = transformType == .complexReal
                ? vDSP_DFT_zrop_CreateSetup(previous, vDSP_Length(count), direction.dftDirection)
                : vDSP_DFT_zop_CreateSetup(previous, vDSP_Length(count), direction.dftDirection)
            guard let setup = made else { throw vDSP.DFTError.invalidSplitComplexCount(
                count: count, transformType: transformType
            ) }
            return setup
        }

        public static func destroySetup(_ setup: OpaquePointer) {
            vDSP_DFT_DestroySetup(setup)
        }
    }

    public struct DFTDoublePrecisionSplitComplexFunctions: vDSP_DiscreteTransformLifecycleFunctions {
        public static func makeDiscreteFourierTransform(
            previous: OpaquePointer? = nil, count: Int, direction: vDSP.FourierTransformDirection,
            transformType: vDSP.DFTTransformType
        ) throws -> OpaquePointer {
            let made = transformType == .complexReal
                ? vDSP_DFT_zrop_CreateSetupD(previous, vDSP_Length(count), direction.dftDirection)
                : vDSP_DFT_zop_CreateSetupD(previous, vDSP_Length(count), direction.dftDirection)
            guard let setup = made else { throw vDSP.DFTError.invalidSplitComplexCount(
                count: count, transformType: transformType
            ) }
            return setup
        }

        public static func destroySetup(_ setup: OpaquePointer) {
            vDSP_DFT_DestroySetupD(setup)
        }
    }

    public struct DFTSinglePrecisionInterleavedFunctions: vDSP_DiscreteTransformLifecycleFunctions {
        public static func makeDiscreteFourierTransform(
            previous: OpaquePointer? = nil, count: Int, direction: vDSP.FourierTransformDirection,
            transformType: vDSP.DFTTransformType
        ) throws -> OpaquePointer {
            let made = vDSP_DFT_Interleaved_CreateSetup(
                previous, vDSP_Length(count), direction.dftDirection,
                transformType == .complexReal ? .interleaved_RealtoComplex : .interleaved_ComplextoComplex)
            guard let setup = made else { throw vDSP.DFTError.invalidInterleavedCount(count: count) }
            return setup
        }

        public static func destroySetup(_ setup: OpaquePointer) {
            vDSP_DFT_Interleaved_DestroySetup(setup)
        }
    }

    public struct DFTDoublePrecisionInterleavedFunctions: vDSP_DiscreteTransformLifecycleFunctions {
        public static func makeDiscreteFourierTransform(
            previous: OpaquePointer? = nil, count: Int, direction: vDSP.FourierTransformDirection,
            transformType: vDSP.DFTTransformType
        ) throws -> OpaquePointer {
            let made = vDSP_DFT_Interleaved_CreateSetupD(
                previous, vDSP_Length(count), direction.dftDirection,
                transformType == .complexReal ? .interleaved_RealtoComplex : .interleaved_ComplextoComplex)
            guard let setup = made else { throw vDSP.DFTError.invalidInterleavedCount(count: count) }
            return setup
        }

        public static func destroySetup(_ setup: OpaquePointer) {
            vDSP_DFT_Interleaved_DestroySetupD(setup)
        }
    }

    public enum DFTError: Error {
        case invalidSplitComplexCount(count: Int, transformType: vDSP.DFTTransformType)
        case invalidInterleavedCount(count: Int)

        public var errorDescription: String? {
            switch self {
            case .invalidSplitComplexCount(let count, let transformType):
                return "No transform of \(count) values can be made for \(transformType)."
            case .invalidInterleavedCount(let count):
                return "No transform of \(count) interleaved values can be made."
            }
        }
    }

    public class DiscreteFourierTransform<T: vDSP_DiscreteFourierTransformable> {
        let setup: OpaquePointer
        let count: Int
        let transformType: vDSP.DFTTransformType

        public init(
            previous: vDSP.DiscreteFourierTransform<Float>? = nil, count: Int,
            direction: vDSP.FourierTransformDirection, transformType: vDSP.DFTTransformType, ofType: T.Type
        ) throws {
            setup = try T.DiscreteFourierTransformFunctions.makeDiscreteFourierTransform(
                previous: previous?.setup, count: count, direction: direction, transformType: transformType)
            self.count = count
            self.transformType = transformType
        }

        public init(
            previousDFT: vDSP.DiscreteFourierTransform<T>?, count: Int,
            direction: vDSP.FourierTransformDirection, transformType: vDSP.DFTTransformType, ofType: T.Type
        ) throws {
            setup = try T.DiscreteFourierTransformFunctions.makeDiscreteFourierTransform(
                previous: previousDFT?.setup, count: count, direction: direction, transformType: transformType)
            self.count = count
            self.transformType = transformType
        }

        // Real input is handed over as two halves, so each list is half as long.
        var listLength: Int { transformType == .complexReal ? count / 2 : count }

        deinit {
            T.DiscreteFourierTransformFunctions.destroySetup(setup)
        }
    }
}

extension vDSP.DiscreteFourierTransform where T == Float {
    public func transform<U: AccelerateBuffer>(real: U, imaginary: U) -> (real: [Float], imaginary: [Float])
    where U.Element == Float {
        var outputReal = [Float](repeating: 0, count: listLength)
        var outputImaginary = outputReal
        transform(
            inputReal: real, inputImaginary: imaginary, outputReal: &outputReal, outputImaginary: &outputImaginary)
        return (outputReal, outputImaginary)
    }

    public func transform<U: AccelerateBuffer, V: AccelerateMutableBuffer>(
        inputReal: U, inputImaginary: U, outputReal: inout V, outputImaginary: inout V
    ) where U.Element == Float, V.Element == Float {
        precondition(inputReal.count >= listLength && inputImaginary.count >= listLength)
        precondition(outputReal.count >= listLength && outputImaginary.count >= listLength)
        inputReal.withUnsafeBufferPointer { real in
            inputImaginary.withUnsafeBufferPointer { imaginary in
                outputReal.withUnsafeMutableBufferPointer { toReal in
                    outputImaginary.withUnsafeMutableBufferPointer { toImaginary in
                        vDSP_DFT_Execute(
                            setup, real.baseAddress!, imaginary.baseAddress!, toReal.baseAddress!,
                            toImaginary.baseAddress!)
                    }
                }
            }
        }
    }
}

extension vDSP.DiscreteFourierTransform where T == Double {
    public func transform<U: AccelerateBuffer>(real: U, imaginary: U) -> (real: [Double], imaginary: [Double])
    where U.Element == Double {
        var outputReal = [Double](repeating: 0, count: listLength)
        var outputImaginary = outputReal
        transform(
            inputReal: real, inputImaginary: imaginary, outputReal: &outputReal, outputImaginary: &outputImaginary)
        return (outputReal, outputImaginary)
    }

    public func transform<U: AccelerateBuffer, V: AccelerateMutableBuffer>(
        inputReal: U, inputImaginary: U, outputReal: inout V, outputImaginary: inout V
    ) where U.Element == Double, V.Element == Double {
        precondition(inputReal.count >= listLength && inputImaginary.count >= listLength)
        precondition(outputReal.count >= listLength && outputImaginary.count >= listLength)
        inputReal.withUnsafeBufferPointer { real in
            inputImaginary.withUnsafeBufferPointer { imaginary in
                outputReal.withUnsafeMutableBufferPointer { toReal in
                    outputImaginary.withUnsafeMutableBufferPointer { toImaginary in
                        vDSP_DFT_ExecuteD(
                            setup, real.baseAddress!, imaginary.baseAddress!, toReal.baseAddress!,
                            toImaginary.baseAddress!)
                    }
                }
            }
        }
    }
}

extension vDSP.DiscreteFourierTransform where T == DSPComplex {
    public func transform<U: AccelerateBuffer>(input: U) -> [DSPComplex] where U.Element == DSPComplex {
        var output = [DSPComplex](repeating: DSPComplex(), count: listLength)
        transform(input: input, output: &output)
        return output
    }

    public func transform<U: AccelerateBuffer, V: AccelerateMutableBuffer>(input: U, output: inout V)
    where U.Element == DSPComplex, V.Element == DSPComplex {
        precondition(input.count >= listLength && output.count >= listLength)
        input.withUnsafeBufferPointer { values in
            output.withUnsafeMutableBufferPointer { made in
                vDSP_DFT_Interleaved_Execute(setup, values.baseAddress!, made.baseAddress!)
            }
        }
    }
}

extension vDSP.DiscreteFourierTransform where T == DSPDoubleComplex {
    public func transform<U: AccelerateBuffer>(input: U) -> [DSPDoubleComplex] where U.Element == DSPDoubleComplex {
        var output = [DSPDoubleComplex](repeating: DSPDoubleComplex(), count: listLength)
        transform(input: input, output: &output)
        return output
    }

    public func transform<U: AccelerateBuffer, V: AccelerateMutableBuffer>(input: U, output: inout V)
    where U.Element == DSPDoubleComplex, V.Element == DSPDoubleComplex {
        precondition(input.count >= listLength && output.count >= listLength)
        input.withUnsafeBufferPointer { values in
            output.withUnsafeMutableBufferPointer { made in
                vDSP_DFT_Interleaved_ExecuteD(setup, values.baseAddress!, made.baseAddress!)
            }
        }
    }
}
