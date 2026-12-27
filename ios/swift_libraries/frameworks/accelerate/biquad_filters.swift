// Chains of two-pole, two-zero filters that keep their state between blocks of samples.
//
// Used by games that shape or equalise sound.
// Uses plain Swift arithmetic on the buffers.
//
// Main parts, in order: the running chain, the precision protocol, the typed filter.

@_exported import Accelerate

// One chain per channel; each section keeps its last two inputs and outputs.
final class BiquadChain {
    let channelCount: Int
    let sectionCount: Int
    private let coefficients: [Double]
    private var state: [Double]

    init?(channelCount: Int, coefficients: [Double], sectionCount: Int) {
        guard channelCount > 0, sectionCount > 0, coefficients.count >= 5 * sectionCount * channelCount else {
            return nil
        }
        self.channelCount = channelCount
        self.sectionCount = sectionCount
        self.coefficients = coefficients
        state = [Double](repeating: 0, count: 4 * sectionCount * channelCount)
    }

    func run(_ input: Double, channel: Int) -> Double {
        var value = input
        for section in 0..<sectionCount {
            let at = channel * sectionCount + section
            let first = 5 * at
            let past = 4 * at
            var made = coefficients[first] * value + coefficients[first + 1] * state[past]
            made += coefficients[first + 2] * state[past + 1]
            made -= coefficients[first + 3] * state[past + 2] + coefficients[first + 4] * state[past + 3]
            state[past + 1] = state[past]
            state[past] = value
            state[past + 3] = state[past + 2]
            state[past + 2] = made
            value = made
        }
        return value
    }
}

public protocol vDSP_BiquadFunctions {
    associatedtype Scalar
    static func makeBiquadSetup(
        channelCount: vDSP_Length, coefficients: [Double], sectionCount: vDSP_Length) -> OpaquePointer?
    static func applySingle<U: AccelerateBuffer, V: AccelerateMutableBuffer>(
        source: U, destination: inout V, delays: UnsafeMutablePointer<Scalar>, setup: vDSP_biquad_Setup,
        sectionCount: vDSP_Length, count: vDSP_Length
    ) where U.Element == Scalar, V.Element == Scalar
    static func applyMulti(
        setup: vDSP_biquadm_SetupD, pInputs: UnsafeMutablePointer<UnsafePointer<Scalar>>,
        pOutputs: UnsafeMutablePointer<UnsafeMutablePointer<Scalar>>, count: vDSP_Length)
    static func destroySetup(channelCount: UInt, biquadSetup: OpaquePointer)
}

public protocol vDSP_FloatingPointBiquadFilterable: BinaryFloatingPoint {
    associatedtype BiquadFunctions: vDSP_BiquadFunctions where BiquadFunctions.Scalar == Self
}

extension Float: vDSP_FloatingPointBiquadFilterable {
    public typealias BiquadFunctions = vDSP.VectorizableFloat
}

extension Double: vDSP_FloatingPointBiquadFilterable {
    public typealias BiquadFunctions = vDSP.VectorizableDouble
}

private func makeChain(
    _ channelCount: vDSP_Length, _ coefficients: [Double], _ sectionCount: vDSP_Length
) -> OpaquePointer? {
    let chain = BiquadChain(
        channelCount: Int(channelCount), coefficients: coefficients, sectionCount: Int(sectionCount))
    return chain.map { OpaquePointer(Unmanaged.passRetained($0).toOpaque()) }
}

private func chain(_ setup: OpaquePointer) -> BiquadChain {
    Unmanaged<BiquadChain>.fromOpaque(UnsafeRawPointer(setup)).takeUnretainedValue()
}

private func runChannels<Value: BinaryFloatingPoint>(
    _ setup: OpaquePointer, _ inputs: UnsafeMutablePointer<UnsafePointer<Value>>,
    _ outputs: UnsafeMutablePointer<UnsafeMutablePointer<Value>>, _ count: Int
) {
    let filter = chain(setup)
    for channel in 0..<filter.channelCount {
        for index in 0..<count {
            outputs[channel][index] = Value(filter.run(Double(inputs[channel][index]), channel: channel))
        }
    }
}

private func runOne<U: AccelerateBuffer, V: AccelerateMutableBuffer>(
    _ setup: OpaquePointer, _ source: U, _ destination: inout V, _ count: Int
) where U.Element: BinaryFloatingPoint, V.Element == U.Element {
    let filter = chain(setup)
    source.withUnsafeBufferPointer { input in
        destination.withUnsafeMutableBufferPointer { output in
            for index in 0..<min(count, input.count, output.count) {
                output[index] = V.Element(filter.run(Double(input[index]), channel: 0))
            }
        }
    }
}

extension vDSP.VectorizableFloat: vDSP_BiquadFunctions {
    public static func makeBiquadSetup(
        channelCount: vDSP_Length, coefficients: [Double], sectionCount: vDSP_Length
    ) -> OpaquePointer? {
        makeChain(channelCount, coefficients, sectionCount)
    }

    public static func applySingle<U: AccelerateBuffer, V: AccelerateMutableBuffer>(
        source: U, destination: inout V, delays: UnsafeMutablePointer<Float>, setup: vDSP_biquad_Setup,
        sectionCount: vDSP_Length, count: vDSP_Length
    ) where U.Element == Float, V.Element == Float {
        runOne(setup, source, &destination, Int(count))
    }

    public static func applyMulti(
        setup: vDSP_biquadm_SetupD, pInputs: UnsafeMutablePointer<UnsafePointer<Float>>,
        pOutputs: UnsafeMutablePointer<UnsafeMutablePointer<Float>>, count: vDSP_Length
    ) {
        runChannels(setup, pInputs, pOutputs, Int(count))
    }

    public static func destroySetup(channelCount: UInt, biquadSetup: OpaquePointer) {
        Unmanaged<BiquadChain>.fromOpaque(UnsafeRawPointer(biquadSetup)).release()
    }
}

extension vDSP.VectorizableDouble: vDSP_BiquadFunctions {
    public static func makeBiquadSetup(
        channelCount: vDSP_Length, coefficients: [Double], sectionCount: vDSP_Length
    ) -> OpaquePointer? {
        makeChain(channelCount, coefficients, sectionCount)
    }

    public static func applySingle<U: AccelerateBuffer, V: AccelerateMutableBuffer>(
        source: U, destination: inout V, delays: UnsafeMutablePointer<Double>, setup: vDSP_biquad_Setup,
        sectionCount: vDSP_Length, count: vDSP_Length
    ) where U.Element == Double, V.Element == Double {
        runOne(setup, source, &destination, Int(count))
    }

    public static func applyMulti(
        setup: vDSP_biquadm_SetupD, pInputs: UnsafeMutablePointer<UnsafePointer<Double>>,
        pOutputs: UnsafeMutablePointer<UnsafeMutablePointer<Double>>, count: vDSP_Length
    ) {
        runChannels(setup, pInputs, pOutputs, Int(count))
    }

    public static func destroySetup(channelCount: UInt, biquadSetup: OpaquePointer) {
        Unmanaged<BiquadChain>.fromOpaque(UnsafeRawPointer(biquadSetup)).release()
    }
}

extension vDSP {
    public struct Biquad<T: vDSP_FloatingPointBiquadFilterable> {
        private let holder: BiquadHolder

        public init?(coefficients: [Double], channelCount: vDSP_Length, sectionCount: vDSP_Length, ofType: T.Type) {
            guard let chain = BiquadChain(
                channelCount: Int(channelCount), coefficients: coefficients, sectionCount: Int(sectionCount))
            else { return nil }
            holder = BiquadHolder(chain)
        }

        public mutating func apply<U: AccelerateBuffer>(input: U) -> [T] where U.Element == T {
            var output = [T](repeating: 0, count: input.count)
            apply(input: input, output: &output)
            return output
        }

        // Several channels lie one after another, each taking an equal share of the samples.
        public mutating func apply<U: AccelerateBuffer, V: AccelerateMutableBuffer>(input: U, output: inout V)
        where U.Element == T, V.Element == T {
            let filter = holder.chain
            let length = input.count / filter.channelCount
            input.withUnsafeBufferPointer { values in
                output.withUnsafeMutableBufferPointer { made in
                    for channel in 0..<filter.channelCount {
                        for index in channel * length..<(channel + 1) * length where index < made.count {
                            made[index] = T(filter.run(Double(values[index]), channel: channel))
                        }
                    }
                }
            }
        }
    }
}

private final class BiquadHolder {
    let chain: BiquadChain

    init(_ chain: BiquadChain) { self.chain = chain }
}
