// Writes and reads effect values in the compact form used to keep them, and says when a moving effect is done.
//
// Used by programs that copy the effects' own entry points.
// Uses the protocol buffer wire form: a numbered field, then its bytes.
//
// Main parts, in order: the writer and reader, the effects' forms, and the end of a movement.

import CoreGraphics
import Foundation

/// The wire form's name for a number held in four bytes.
private let fourByteField: UInt64 = 5

public struct ProtobufEncoder {
    var data = Data()

    mutating func write(_ value: Float, field: Int) {
        writeCount(UInt64(field) << 3 | fourByteField)
        let bits = value.bitPattern
        (0..<4).forEach { data.append(UInt8(truncatingIfNeeded: bits >> (8 * $0))) }
    }

    private mutating func writeCount(_ value: UInt64) {
        var rest = value
        while rest >= 0x80 {
            data.append(UInt8(truncatingIfNeeded: rest) | 0x80)
            rest >>= 7
        }
        data.append(UInt8(rest))
    }
}

public struct ProtobufDecoder {
    private let data: [UInt8]
    private var position = 0

    init(_ data: Data) { self.data = Array(data) }

    private struct CutShort: Error {}

    /// The number and value of every four-byte field; other kinds of field are passed over.
    mutating func floats() throws -> [Int: Float] {
        var found: [Int: Float] = [:]
        while position < data.count {
            let key = try readCount()
            switch key & 7 {
            case 0: _ = try readCount()
            case 1: _ = try readBytes(8)
            case 2: _ = try readBytes(Int(try readCount()))
            case fourByteField:
                let bits = try readBytes(4).reversed().reduce(UInt32(0)) { $0 << 8 | UInt32($1) }
                found[Int(key >> 3)] = Float(bitPattern: bits)
            default: throw CutShort()
            }
        }
        return found
    }

    private mutating func readBytes(_ count: Int) throws -> ArraySlice<UInt8> {
        guard count >= 0, count <= data.count - position else { throw CutShort() }
        defer { position += count }
        return data[position..<(position + count)]
    }

    private mutating func readCount() throws -> UInt64 {
        var value: UInt64 = 0
        for shift in stride(from: 0, to: 64, by: 7) {
            let byte = try readBytes(1).first ?? 0
            value |= UInt64(byte & 0x7f) << UInt64(shift)
            if byte < 0x80 { return value }
        }
        throw CutShort()
    }
}

extension _ColorMatrix {
    public func encode(to encoder: inout ProtobufEncoder) {
        for (index, value) in rows.flatMap({ $0 }).enumerated() { encoder.write(value, field: index + 1) }
    }

    nonisolated public init(from decoder: inout ProtobufDecoder) throws {
        let found = try decoder.floats()
        let same = _ColorMatrix().rows.flatMap { $0 }
        let values = same.indices.map { found[$0 + 1] ?? same[$0] }
        self.init(floatArray: values)
    }
}

extension _OpacityEffect {
    nonisolated public init(from decoder: inout ProtobufDecoder) throws {
        self.init(opacity: Double(try decoder.floats()[1] ?? 1))
    }
}

extension _ScaleEffect {
    nonisolated public init(from decoder: inout ProtobufDecoder) throws {
        let found = try decoder.floats()
        self.init(
            scale: CGSize(width: CGFloat(found[1] ?? 1), height: CGFloat(found[2] ?? 1)),
            anchor: UnitPoint(x: CGFloat(found[3] ?? 0.5), y: CGFloat(found[4] ?? 0.5)))
    }

    nonisolated public static func _makeView(
        modifier: _GraphValue<_ScaleEffect>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let effect = moved(modifier.value, inputs, "effect")
        return body(_Graph(), inputs).changing { item in item.transformed { effect.effectValue(size: $0) } }
    }
}

/// Where a moving value is, where it goes, and how fast.
public struct AnimationSettlingContext<Value: VectorArithmetic> {
    public var value: Value
    public var target: Value
    public var velocity: Value

    /// Whether the rest of the movement is too small to be seen.
    func isSettled(within distance: Double) -> Bool {
        var remaining = target
        remaining -= value
        let limit = distance * distance
        return remaining.magnitudeSquared < limit && velocity.magnitudeSquared < limit
    }
}

extension _BlurEffect {
    nonisolated public static func shouldFinishEarly(in context: AnimationSettlingContext<CGFloat>) -> Bool {
        return context.isSettled(within: 0.1)
    }
}

extension _OpacityEffect {
    nonisolated public static func shouldFinishEarly(in context: AnimationSettlingContext<Double>) -> Bool {
        return context.isSettled(within: 1.0 / 255)
    }
}

extension _MaskEffect where Mask: Equatable {
    nonisolated public static func == (first: Self, second: Self) -> Bool { return first.mask == second.mask }
}
