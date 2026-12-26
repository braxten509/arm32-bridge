// Lets visual effects read a view's final place and change how it is drawn.
//
// Used by programs through `visualEffect`, and by `scroll_transitions.swift`.
// Uses the normal view modifiers and the layout's record of positions.
//
// Main parts, in order: visual effect protocol, combining effects, `placed`, and applying them to views.

import CoreGraphics
import CoreImage

public protocol VisualEffect: Sendable, Animatable {
    static func _makeVisualEffect(
        effect: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs
    static func _makeTransform(effect: _GraphValue<Self>, inputs: _ViewInputs) -> _VisualEffectTransformOutputs
}

public struct _VisualEffectTransformOutputs {
    var transform: (CGSize) -> ProjectionTransform = { _ in ProjectionTransform() }
}

extension VisualEffect {
    public static func _makeTransform(
        effect: _GraphValue<Self>, inputs: _ViewInputs
    ) -> _VisualEffectTransformOutputs {
        return _VisualEffectTransformOutputs()
    }
}

extension VisualEffect where Self: ViewModifier {
    public static func _makeVisualEffect(
        effect: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return _makeView(modifier: effect, inputs: inputs, body: body)
    }
}

extension VisualEffect where Self: GeometryEffect {
    public static func _makeTransform(
        effect: _GraphValue<Self>, inputs: _ViewInputs
    ) -> _VisualEffectTransformOutputs {
        return _VisualEffectTransformOutputs(transform: effect.value.effectValue(size:))
    }
}

extension _OpacityEffect: VisualEffect {}
extension _BlurEffect: VisualEffect {}
extension _BlendModeEffect: VisualEffect, @unchecked Sendable {}
extension _Rotation3DEffect: VisualEffect, @unchecked Sendable {}
extension _OffsetEffect: VisualEffect, @unchecked Sendable {}
extension _ScaleEffect: VisualEffect, @unchecked Sendable {}
extension _RotationEffect: VisualEffect, @unchecked Sendable {}
extension _TransformEffect: VisualEffect, @unchecked Sendable {}
extension _ProjectionEffect: VisualEffect, @unchecked Sendable {}

public struct EmptyVisualEffect: VisualEffect {
    public init() {}
    public static func _makeVisualEffect(
        effect: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(_Graph(), inputs)
    }
}

extension ModifiedContent: Animatable where Content: VisualEffect, Modifier: VisualEffect {
    public var animatableData: AnimatablePair<Content.AnimatableData, Modifier.AnimatableData> {
        get { return .init(content.animatableData, modifier.animatableData) }
        set { (content.animatableData, modifier.animatableData) = (newValue.first, newValue.second) }
    }
}

extension ModifiedContent: VisualEffect, @unchecked Sendable where Content: VisualEffect, Modifier: VisualEffect {
    public static func _makeVisualEffect(
        effect: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return Modifier._makeVisualEffect(effect: _GraphValue(effect.value.modifier), inputs: inputs) { _, inside in
            let node = inside.node.child("inner visual effect", Content.self)
            return node.remaking {
                Content._makeVisualEffect(
                    effect: _GraphValue(effect.value.content), inputs: inside.at(node), body: body)
            }
        }
    }
}

private struct VisualColorEffect: ViewModifier, VisualEffect, @unchecked Sendable {
    let filter: () -> CIFilter?
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let filter = modifier.value.filter()
        return drawingGroup(body(_Graph(), inputs), inputs) { view in
            view.layer.setValue(filter.map { [$0] } ?? [], forKey: "filters")
        }
    }
}

extension VisualEffect {
    public func combining<Effect: VisualEffect>(_ effect: Effect) -> ModifiedContent<Self, Effect> {
        return ModifiedContent(content: self, modifier: effect)
    }

    public func offset(_ offset: CGSize) -> some VisualEffect { return combining(_OffsetEffect(offset: offset)) }
    public func offset(x: CGFloat = 0, y: CGFloat = 0) -> some VisualEffect {
        return offset(CGSize(width: x, height: y))
    }
    public func scaleEffect(_ scale: CGSize, anchor: UnitPoint = .center) -> some VisualEffect {
        return combining(_ScaleEffect(scale: scale, anchor: anchor))
    }
    public func scaleEffect(_ scale: CGFloat, anchor: UnitPoint = .center) -> some VisualEffect {
        return scaleEffect(CGSize(width: scale, height: scale), anchor: anchor)
    }
    public func scaleEffect(x: CGFloat = 1, y: CGFloat = 1, anchor: UnitPoint = .center) -> some VisualEffect {
        return scaleEffect(CGSize(width: x, height: y), anchor: anchor)
    }
    public func rotationEffect(_ angle: Angle, anchor: UnitPoint = .center) -> some VisualEffect {
        return combining(_RotationEffect(angle: angle, anchor: anchor))
    }
    public func transformEffect(_ transform: CGAffineTransform) -> some VisualEffect {
        return combining(_TransformEffect(transform: transform))
    }
    public func transformEffect(_ transform: ProjectionTransform) -> some VisualEffect {
        return combining(_ProjectionEffect(transform: transform))
    }
    public func rotation3DEffect(
        _ angle: Angle, axis: (x: CGFloat, y: CGFloat, z: CGFloat), anchor: UnitPoint = .center,
        anchorZ: CGFloat = 0, perspective: CGFloat = 1
    ) -> some VisualEffect {
        return combining(
            _Rotation3DEffect(angle: angle, axis: axis, anchor: anchor, anchorZ: anchorZ, perspective: perspective))
    }
    public func blendMode(_ blendMode: BlendMode) -> some VisualEffect {
        return combining(_BlendModeEffect(blendMode: blendMode))
    }
    public func opacity(_ opacity: Double) -> some VisualEffect {
        return combining(_OpacityEffect(opacity: opacity))
    }
    public func blur(radius: CGFloat, opaque: Bool = false) -> some VisualEffect {
        return combining(_BlurEffect(radius: radius, opaque: opaque))
    }
    public func brightness(_ amount: Double) -> some VisualEffect {
        return combining(
            VisualColorEffect { CIFilter(name: "CIColorControls", parameters: ["inputBrightness": amount]) })
    }
    public func contrast(_ amount: Double) -> some VisualEffect {
        return combining(VisualColorEffect { CIFilter(name: "CIColorControls", parameters: ["inputContrast": amount]) })
    }
    public func saturation(_ amount: Double) -> some VisualEffect {
        return combining(
            VisualColorEffect { CIFilter(name: "CIColorControls", parameters: ["inputSaturation": amount]) })
    }
    public func grayscale(_ amount: Double) -> some VisualEffect { return saturation(1 - min(1, max(0, amount))) }
    public func hueRotation(_ angle: Angle) -> some VisualEffect {
        return combining(VisualColorEffect { CIFilter(name: "CIHueAdjust", parameters: ["inputAngle": angle.radians]) })
    }
}

/// `output` drawn with the effect that `make` gives for its place, which is asked again as that changes.
func placed<Effect: VisualEffect>(
    _ output: _ViewOutputs, _ inputs: _ViewInputs, with make: @escaping (Spot) -> Effect?
) -> _ViewOutputs {
    let spot = inputs.node.kept["visual effect place"] as? Spot ?? Spot(inputs.around.spaces)
    inputs.node.kept["visual effect place"] = spot
    var previous: CGRect?
    let placed = output.gathering { items in
        guard !items.isEmpty else { return [] }
        return [
            layered(items, .center).placed { place, look, host, put in
                spot.note(place.rectangle, look, host)
                guard let value = make(spot) else { return put(place, look, host) }
                let node = inputs.node.child("visual effect", Effect.self)
                node.remaking {
                    let changed = Effect._makeVisualEffect(
                        effect: _GraphValue(value), inputs: inputs.at(node)
                    ) { _, _ in output }
                    layered(changed.items(), .center).place(place, look, host)
                }
                previous = spot.onScreen(CGRect(origin: .zero, size: place.rectangle.size))
            }
        ]
    }
    inputs.node.keep("visual effect")
    inputs.node.updates.watch(inputs.node) {
        guard spot.isWatched, let previous else { return }
        let current = spot.onScreen(CGRect(origin: .zero, size: spot.rectangle.size))
        if current != previous { inputs.node.updates.arrangeAgain() }
    }
    return placed
}

private struct GeometryVisualEffect<Effect: VisualEffect>: ViewModifier {
    let effect: @Sendable (EmptyVisualEffect, GeometryProxy) -> Effect
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let effect = modifier.value.effect
        return placed(body(_Graph(), inputs), inputs) { spot in
            inputs.node.reading { effect(EmptyVisualEffect(), GeometryProxy(spot: spot)) }
        }
    }
}

extension View {
    nonisolated public func visualEffect(
        _ effect: @escaping @Sendable (EmptyVisualEffect, GeometryProxy) -> some VisualEffect
    ) -> some View {
        return modifier(GeometryVisualEffect(effect: effect))
    }
}
