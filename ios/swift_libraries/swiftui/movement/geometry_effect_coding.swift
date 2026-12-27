// Keeps the offset and turning effects in their compact form, and says when a turn is done.
//
// Used by programs that call the effects' own entry points.
// Uses the protocol buffer writer and reader of `effect_coding.swift`.
//
// Main parts, in order: offsets, turns in the plane, and turns in space.

import CoreGraphics

extension _OffsetEffect {
    nonisolated public init(from decoder: inout ProtobufDecoder) throws {
        let found = try decoder.floats()
        self.init(offset: CGSize(width: CGFloat(found[1] ?? 0), height: CGFloat(found[2] ?? 0)))
    }

    nonisolated public static func _makeView(
        modifier: _GraphValue<_OffsetEffect>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let effect = moved(modifier.value, inputs, "effect")
        return body(_Graph(), inputs).changing { item in item.transformed { effect.effectValue(size: $0) } }
    }
}

extension _RotationEffect {
    public struct Data {
        let effect: _RotationEffect
    }

    nonisolated public init(from decoder: inout ProtobufDecoder) throws {
        let found = try decoder.floats()
        self.init(
            angle: Angle(radians: Double(found[1] ?? 0)),
            anchor: UnitPoint(x: CGFloat(found[2] ?? 0.5), y: CGFloat(found[3] ?? 0.5)))
    }

    nonisolated public static func shouldFinishEarly(
        in context: AnimationSettlingContext<AnimatableData>
    ) -> Bool {
        return context.isSettled(within: 0.01)
    }
}

extension _RotationEffect.Data {
    public func encode(to encoder: inout ProtobufEncoder) throws {
        let values = [CGFloat(effect.angle.radians), effect.anchor.x, effect.anchor.y]
        for (index, value) in values.enumerated() { encoder.write(Float(value), field: index + 1) }
    }
}

extension _Rotation3DEffect {
    public struct Data {
        let effect: _Rotation3DEffect
    }
}

extension _Rotation3DEffect.Data {
    public func encode(to encoder: inout ProtobufEncoder) throws {
        let values = [
            CGFloat(effect.angle.radians), effect.axis.x, effect.axis.y, effect.axis.z, effect.anchor.x,
            effect.anchor.y, effect.anchorZ, effect.perspective,
        ]
        for (index, value) in values.enumerated() { encoder.write(Float(value), field: index + 1) }
    }
}
