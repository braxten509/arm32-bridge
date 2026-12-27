// The older form of the discrete transform, and the choice of real or complex input.
//
// Used by games that use the failable transform.
// Uses Accelerate's C transform routines.
//
// Main parts, in order: transform kinds, precision markers, the transform class.

@_exported import Accelerate

extension vDSP {
    public enum DFTTransformType {
        case complexComplex
        case complexReal
    }

    public struct VectorizableFloat {
        public typealias Scalar = Float
    }

    public struct VectorizableDouble {
        public typealias Scalar = Double
    }
}

public protocol vDSP_DFTFunctions {
    associatedtype Scalar
    static func makeDFTSetup<T: vDSP_FloatingPointDiscreteFourierTransformable>(
        previous: vDSP.DFT<T>?, count: Int, direction: vDSP.FourierTransformDirection,
        transformType: vDSP.DFTTransformType) -> OpaquePointer?
    static func transform<U: AccelerateBuffer, V: AccelerateMutableBuffer>(
        dftSetup: OpaquePointer, inputReal: U, inputImaginary: U, outputReal: inout V, outputImaginary: inout V)
    where U.Element == Scalar, U.Element == V.Element
    static func destroySetup(_ setup: OpaquePointer)
}

public protocol vDSP_FloatingPointDiscreteFourierTransformable: BinaryFloatingPoint {
    associatedtype DFTFunctions: vDSP_DFTFunctions where DFTFunctions.Scalar == Self
}

extension Float: vDSP_FloatingPointDiscreteFourierTransformable {
    public typealias DFTFunctions = vDSP.VectorizableFloat
}

extension Double: vDSP_FloatingPointDiscreteFourierTransformable {
    public typealias DFTFunctions = vDSP.VectorizableDouble
}

extension vDSP.VectorizableFloat: vDSP_DFTFunctions {
    public static func makeDFTSetup<T: vDSP_FloatingPointDiscreteFourierTransformable>(
        previous: vDSP.DFT<T>? = nil, count: Int, direction: vDSP.FourierTransformDirection,
        transformType: vDSP.DFTTransformType
    ) -> OpaquePointer? {
        transformType == .complexReal
            ? vDSP_DFT_zrop_CreateSetup(previous?.setup, vDSP_Length(count), direction.dftDirection)
            : vDSP_DFT_zop_CreateSetup(previous?.setup, vDSP_Length(count), direction.dftDirection)
    }

    public static func transform<U: AccelerateBuffer, V: AccelerateMutableBuffer>(
        dftSetup: OpaquePointer, inputReal: U, inputImaginary: U, outputReal: inout V, outputImaginary: inout V
    ) where U.Element == Float, V.Element == Float {
        inputReal.withUnsafeBufferPointer { real in
            inputImaginary.withUnsafeBufferPointer { imaginary in
                outputReal.withUnsafeMutableBufferPointer { toReal in
                    outputImaginary.withUnsafeMutableBufferPointer { toImaginary in
                        vDSP_DFT_Execute(
                            dftSetup, real.baseAddress!, imaginary.baseAddress!, toReal.baseAddress!,
                            toImaginary.baseAddress!)
                    }
                }
            }
        }
    }

    public static func destroySetup(_ setup: OpaquePointer) {
        vDSP_DFT_DestroySetup(setup)
    }
}

extension vDSP.VectorizableDouble: vDSP_DFTFunctions {
    public static func makeDFTSetup<T: vDSP_FloatingPointDiscreteFourierTransformable>(
        previous: vDSP.DFT<T>? = nil, count: Int, direction: vDSP.FourierTransformDirection,
        transformType: vDSP.DFTTransformType
    ) -> OpaquePointer? {
        transformType == .complexReal
            ? vDSP_DFT_zrop_CreateSetupD(previous?.setup, vDSP_Length(count), direction.dftDirection)
            : vDSP_DFT_zop_CreateSetupD(previous?.setup, vDSP_Length(count), direction.dftDirection)
    }

    public static func transform<U: AccelerateBuffer, V: AccelerateMutableBuffer>(
        dftSetup: OpaquePointer, inputReal: U, inputImaginary: U, outputReal: inout V, outputImaginary: inout V
    ) where U.Element == Double, V.Element == Double {
        inputReal.withUnsafeBufferPointer { real in
            inputImaginary.withUnsafeBufferPointer { imaginary in
                outputReal.withUnsafeMutableBufferPointer { toReal in
                    outputImaginary.withUnsafeMutableBufferPointer { toImaginary in
                        vDSP_DFT_ExecuteD(
                            dftSetup, real.baseAddress!, imaginary.baseAddress!, toReal.baseAddress!,
                            toImaginary.baseAddress!)
                    }
                }
            }
        }
    }

    public static func destroySetup(_ setup: OpaquePointer) {
        vDSP_DFT_DestroySetupD(setup)
    }
}

extension vDSP {
    public class DFT<T: vDSP_FloatingPointDiscreteFourierTransformable> {
        let setup: OpaquePointer
        let listLength: Int

        public init?(
            previous: vDSP.DFT<T>? = nil, count: Int, direction: vDSP.FourierTransformDirection,
            transformType: vDSP.DFTTransformType, ofType: T.Type
        ) {
            guard let setup = T.DFTFunctions.makeDFTSetup(
                previous: previous, count: count, direction: direction, transformType: transformType)
            else { return nil }
            self.setup = setup
            listLength = transformType == .complexReal ? count / 2 : count
        }

        public func transform<U: AccelerateBuffer>(inputReal: U, inputImaginary: U) -> (real: [T], imaginary: [T])
        where U.Element == T {
            var real = [T](repeating: 0, count: listLength)
            var imaginary = real
            transform(
                inputReal: inputReal, inputImaginary: inputImaginary, outputReal: &real,
                outputImaginary: &imaginary)
            return (real, imaginary)
        }

        public func transform<U: AccelerateBuffer, V: AccelerateMutableBuffer>(
            inputReal: U, inputImaginary: U, outputReal: inout V, outputImaginary: inout V
        ) where U.Element == T, V.Element == T {
            precondition(inputReal.count >= listLength && inputImaginary.count >= listLength)
            precondition(outputReal.count >= listLength && outputImaginary.count >= listLength)
            T.DFTFunctions.transform(
                dftSetup: setup, inputReal: inputReal, inputImaginary: inputImaginary, outputReal: &outputReal,
                outputImaginary: &outputImaginary)
        }

        deinit {
            T.DFTFunctions.destroySetup(setup)
        }
    }
}
