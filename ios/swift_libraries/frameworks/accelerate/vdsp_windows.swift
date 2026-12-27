// Makes window shapes that soften the ends of a block of samples
//
// Used by games that process audio or other lists of numbers.
// Uses Plain Swift loops, one value at a time.
//
// Main parts, in order: choices, filling, new lists.

import Foundation
@_exported import Accelerate

public protocol vDSP_FloatingPointGeneratable: BinaryFloatingPoint {}

extension Float: vDSP_FloatingPointGeneratable {}
extension Double: vDSP_FloatingPointGeneratable {}

extension vDSP {
    public enum WindowSequence {
        case hanningNormalized
        case hanningDenormalized
        case hamming
        case blackman
    }

    public static func window<T: vDSP_FloatingPointGeneratable>(
        ofType: T.Type, usingSequence sequence: WindowSequence, count: Int, isHalfWindow: Bool
    ) -> [T] {
        precondition(count > 0)
        let length = isHalfWindow ? (count + 1) / 2 : count
        var result = [T](repeating: 0, count: count)
        for index in 0..<length { result[index] = T(windowValue(sequence, index, count)) }
        return result
    }

    public static func formWindow<V>(
        usingSequence sequence: WindowSequence, result: inout V, isHalfWindow: Bool
    ) where V: AccelerateMutableBuffer, V.Element == Float {
        number(&result) { index, count in
            isHalfWindow && index >= (count + 1) / 2 ? 0 : Float(windowValue(sequence, index, count))
        }
    }

    public static func formWindow<V>(
        usingSequence sequence: WindowSequence, result: inout V, isHalfWindow: Bool
    ) where V: AccelerateMutableBuffer, V.Element == Double {
        number(&result) { index, count in
            isHalfWindow && index >= (count + 1) / 2 ? 0 : Double(windowValue(sequence, index, count))
        }
    }
}

private func windowValue(_ sequence: vDSP.WindowSequence, _ index: Int, _ count: Int) -> Double {
    let turn = 2 * Double.pi * Double(index) / Double(count)
    switch sequence {
    case .hanningNormalized: return (2.0 / 3.0).squareRoot() * (1 - Swift._cos(turn))
    case .hanningDenormalized: return 0.5 * (1 - Swift._cos(turn))
    case .hamming: return 0.54 - 0.46 * Swift._cos(turn)
    case .blackman: return 0.42 - 0.5 * Swift._cos(turn) + 0.08 * Swift._cos(2 * turn)
    }
}
