// Fast Fourier transforms and cosine transforms over lists of samples.
//
// Used by games that analyse or shape sound.
// Uses Accelerate's C transform routines.
//
// Main parts, in order: choices, split complex precision, the fast transform, the cosine transform.

@_exported import Accelerate

extension vDSP {
    public enum FourierTransformDirection {
        case forward
        case inverse

        public var dftDirection: vDSP_DFT_Direction {
            self == .forward ? .FORWARD : .INVERSE
        }

        public var fftDirection: FFTDirection {
            self == .forward ? FFTDirection(1) : FFTDirection(-1)
        }
    }

    public enum Radix {
        case radix2
        case radix3
        case radix5

        public var fftRadix: FFTRadix {
            switch self {
            case .radix2: return FFTRadix(0)
            case .radix3: return FFTRadix(1)
            case .radix5: return FFTRadix(2)
            }
        }
    }
}

public protocol vDSP_FourierTransformFunctions {
    associatedtype SplitComplex
    static func makeFFTSetup(log2n: vDSP_Length, radix: vDSP.Radix) -> OpaquePointer?
    static func transform(
        fftSetup: OpaquePointer, log2n: vDSP_Length, source: UnsafePointer<SplitComplex>,
        destination: UnsafeMutablePointer<SplitComplex>, direction: vDSP.FourierTransformDirection)
    static func transform2D(
        fftSetup: OpaquePointer, width: Int, height: Int, source: UnsafePointer<SplitComplex>,
        destination: UnsafeMutablePointer<SplitComplex>, direction: vDSP.FourierTransformDirection)
    static func destroySetup(_ setup: OpaquePointer)
}

public protocol vDSP_FourierTransformable {
    associatedtype FFTFunctions: vDSP_FourierTransformFunctions where FFTFunctions.SplitComplex == Self
}

extension DSPSplitComplex: vDSP_FourierTransformable {
    public typealias FFTFunctions = vDSP_SplitComplexFloat
}

extension DSPDoubleSplitComplex: vDSP_FourierTransformable {
    public typealias FFTFunctions = vDSP_SplitComplexDouble
}

public struct vDSP_SplitComplexFloat: vDSP_FourierTransformFunctions {
    public typealias SplitComplex = DSPSplitComplex

    public static func makeFFTSetup(log2n: vDSP_Length, radix: vDSP.Radix) -> OpaquePointer? {
        vDSP_create_fftsetup(log2n, radix.fftRadix)
    }

    public static func transform(
        fftSetup: OpaquePointer, log2n: vDSP_Length, source: UnsafePointer<DSPSplitComplex>,
        destination: UnsafeMutablePointer<DSPSplitComplex>, direction: vDSP.FourierTransformDirection
    ) {
        // A real transform of 2^log2n samples keeps them as half as many complex pairs.
        let pairs = log2n > 0 ? 1 << (Int(log2n) - 1) : 0
        destination.pointee.realp.update(from: source.pointee.realp, count: pairs)
        destination.pointee.imagp.update(from: source.pointee.imagp, count: pairs)
        vDSP_fft_zrip(fftSetup, destination, 1, log2n, direction.fftDirection)
    }

    public static func transform2D(
        fftSetup: OpaquePointer, width: Int, height: Int, source: UnsafePointer<DSPSplitComplex>,
        destination: UnsafeMutablePointer<DSPSplitComplex>, direction: vDSP.FourierTransformDirection
    ) {
        vDSP_fft2d_zrop(
            fftSetup, source, 1, 0, destination, 1, 0, vDSP_Length(width.trailingZeroBitCount),
            vDSP_Length(height.trailingZeroBitCount), direction.fftDirection)
    }

    public static func destroySetup(_ setup: OpaquePointer) {
        vDSP_destroy_fftsetup(setup)
    }
}

public struct vDSP_SplitComplexDouble: vDSP_FourierTransformFunctions {
    public typealias SplitComplex = DSPDoubleSplitComplex

    public static func makeFFTSetup(log2n: vDSP_Length, radix: vDSP.Radix) -> OpaquePointer? {
        vDSP_create_fftsetupD(log2n, radix.fftRadix)
    }

    public static func transform(
        fftSetup: OpaquePointer, log2n: vDSP_Length, source: UnsafePointer<DSPDoubleSplitComplex>,
        destination: UnsafeMutablePointer<DSPDoubleSplitComplex>, direction: vDSP.FourierTransformDirection
    ) {
        let pairs = log2n > 0 ? 1 << (Int(log2n) - 1) : 0
        destination.pointee.realp.update(from: source.pointee.realp, count: pairs)
        destination.pointee.imagp.update(from: source.pointee.imagp, count: pairs)
        vDSP_fft_zripD(fftSetup, destination, 1, log2n, direction.fftDirection)
    }

    public static func transform2D(
        fftSetup: OpaquePointer, width: Int, height: Int, source: UnsafePointer<DSPDoubleSplitComplex>,
        destination: UnsafeMutablePointer<DSPDoubleSplitComplex>, direction: vDSP.FourierTransformDirection
    ) {
        vDSP_fft2d_zropD(
            fftSetup, source, 1, 0, destination, 1, 0, vDSP_Length(width.trailingZeroBitCount),
            vDSP_Length(height.trailingZeroBitCount), direction.fftDirection)
    }

    public static func destroySetup(_ setup: OpaquePointer) {
        vDSP_destroy_fftsetupD(setup)
    }
}

extension vDSP {
    public class FFT<T: vDSP_FourierTransformable> {
        let log2n: vDSP_Length
        let setup: OpaquePointer

        public init?(log2n: vDSP_Length, radix: vDSP.Radix, ofType: T.Type) {
            guard let setup = T.FFTFunctions.makeFFTSetup(log2n: log2n, radix: radix) else { return nil }
            self.log2n = log2n
            self.setup = setup
        }

        public func transform<T: vDSP_FourierTransformable>(
            input: T, output: inout T, direction: vDSP.FourierTransformDirection
        ) {
            withUnsafePointer(to: input) { source in
                T.FFTFunctions.transform(
                    fftSetup: setup, log2n: log2n, source: source, destination: &output, direction: direction)
            }
        }

        public func forward(input: DSPSplitComplex, output: inout DSPSplitComplex) {
            transform(input: input, output: &output, direction: .forward)
        }

        public func inverse(input: DSPSplitComplex, output: inout DSPSplitComplex) {
            transform(input: input, output: &output, direction: .inverse)
        }

        deinit {
            T.FFTFunctions.destroySetup(setup)
        }
    }

    public class FFT2D<T: vDSP_FourierTransformable>: FFT<T> {
        private let width: Int
        private let height: Int

        public required init?(width: Int, height: Int, ofType: T.Type) {
            self.width = width
            self.height = height
            let log2n = vDSP_Length(max(width.trailingZeroBitCount, height.trailingZeroBitCount))
            super.init(log2n: log2n, radix: .radix2, ofType: ofType)
        }

        public override func transform<T: vDSP_FourierTransformable>(
            input: T, output: inout T, direction: vDSP.FourierTransformDirection
        ) {
            withUnsafePointer(to: input) { source in
                T.FFTFunctions.transform2D(
                    fftSetup: setup, width: width, height: height, source: source, destination: &output,
                    direction: direction)
            }
        }
    }

    public enum DCTTransformType: CaseIterable {
        case II
        case III
        case IV

        public var dctType: vDSP_DCT_Type {
            switch self {
            case .II: return .II
            case .III: return .III
            case .IV: return .IV
            }
        }
    }

    public class DCT {
        let count: Int
        let setup: vDSP_DFT_Setup

        public init?(previous: vDSP.DCT? = nil, count: Int, transformType: vDSP.DCTTransformType) {
            guard let setup = vDSP_DCT_CreateSetup(previous?.setup, vDSP_Length(count), transformType.dctType)
            else { return nil }
            self.count = count
            self.setup = setup
        }

        public func transform<U: AccelerateBuffer>(_ vector: U) -> [Float] where U.Element == Float {
            var result = [Float](repeating: 0, count: count)
            transform(vector, result: &result)
            return result
        }

        public func transform<U: AccelerateBuffer, V: AccelerateMutableBuffer>(_ vector: U, result: inout V)
        where U.Element == Float, V.Element == Float {
            precondition(vector.count >= count && result.count >= count)
            vector.withUnsafeBufferPointer { input in
                result.withUnsafeMutableBufferPointer { output in
                    vDSP_DCT_Execute(setup, input.baseAddress!, output.baseAddress!)
                }
            }
        }

        deinit {
            vDSP_DFT_DestroySetup(setup)
        }
    }
}
