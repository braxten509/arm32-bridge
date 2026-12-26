// Applies clipping, masking and color effects to a finished group of views.
//
// Used by drawing modifiers and effects that change a view's color.
// Uses the layout group, Core Animation's filters, and Core Image for the canvas's color table.
//
// Main parts, in order: color matrices, blending, clipping, masks, blur, shadows, grouping, turning around
// and hiding, and the modifiers.

import CoreGraphics
import CoreImage
import Foundation
import QuartzCore
import UIKit

@frozen
public struct ColorMatrix: Equatable, Sendable {
    public var r1: Float = 1
    public var r2: Float = 0
    public var r3: Float = 0
    public var r4: Float = 0
    public var r5: Float = 0
    public var g1: Float = 0
    public var g2: Float = 1
    public var g3: Float = 0
    public var g4: Float = 0
    public var g5: Float = 0
    public var b1: Float = 0
    public var b2: Float = 0
    public var b3: Float = 1
    public var b4: Float = 0
    public var b5: Float = 0
    public var a1: Float = 0
    public var a2: Float = 0
    public var a3: Float = 0
    public var a4: Float = 1
    public var a5: Float = 0

    public init() {}

    func filter() -> CIFilter? {
        return CIFilter(
            name: "CIColorMatrix",
            parameters: [
                "inputRVector": colorVector(r1, r2, r3, r4),
                "inputGVector": colorVector(g1, g2, g3, g4),
                "inputBVector": colorVector(b1, b2, b3, b4),
                "inputAVector": colorVector(a1, a2, a3, a4),
                "inputBiasVector": colorVector(r5, g5, b5, a5),
            ])
    }

    private func colorVector(_ red: Float, _ green: Float, _ blue: Float, _ alpha: Float) -> CIVector {
        return CIVector(x: CGFloat(red), y: CGFloat(green), z: CGFloat(blue), w: CGFloat(alpha))
    }
}

func drawingGroup(
    _ output: _ViewOutputs, _ inputs: _ViewInputs, _ update: @escaping (PartsView) -> Void
) -> _ViewOutputs {
    return output.gathering { items in
        guard !items.isEmpty else { return [] }
        return [grouped(layered(items, .center), inputs, "drawing group", update)]
    }
}

/// Mixes the colors of a view with those behind it.
@frozen
nonisolated public struct _BlendModeEffect: ViewModifier, Animatable, Equatable {
    public var blendMode: BlendMode
    public typealias Body = Never
    public typealias AnimatableData = EmptyAnimatableData
    @inlinable
    public init(blendMode: BlendMode) { self.blendMode = blendMode }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return drawingGroup(body(_Graph(), inputs), inputs) { view in
            view.layer.compositingFilter = modifier.value.blendMode.filterName
        }
    }
}

@frozen
nonisolated public struct _ClipEffect<ClipShape: Shape>: ViewModifier, Animatable {
    public var shape: ClipShape
    public var style: FillStyle
    public typealias Body = Never

    public init(shape: ClipShape, style: FillStyle = FillStyle()) { (self.shape, self.style) = (shape, style) }
    public var animatableData: ClipShape.AnimatableData {
        get { return shape.animatableData }
        set { shape.animatableData = newValue }
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let effect = moved(modifier.value, inputs, "clip")
        return drawingGroup(body(_Graph(), inputs), inputs) { view in
            let mask = inputs.node.kept["clip outline"] as? CAShapeLayer ?? CAShapeLayer()
            inputs.node.kept["clip outline"] = mask
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            mask.frame = view.bounds
            mask.path = effect.shape.path(in: view.bounds).cgPath
            mask.fillRule = effect.style.isEOFilled ? .evenOdd : .nonZero
            mask.allowsEdgeAntialiasing = effect.style.isAntialiased
            view.layer.mask = mask
            CATransaction.commit()
        }
    }
}

/// `foreground` shown only where `mask` is solid.
private func masked<Mask: View>(
    _ foreground: _ViewOutputs, _ mask: Mask, _ alignment: Alignment, _ inputs: _ViewInputs
) -> _ViewOutputs {
    let mask = make(mask, "mask content", inputs)
    return drawingGroup(foreground, inputs) { view in
        let holder = inputs.node.kept["mask parts"] as? PartsView ?? PartsView()
        inputs.node.kept["mask parts"] = holder
        holder.frame = view.bounds
        let item = layered(mask.items(), alignment)
        holder.arrange {
            let bounds = holder.bounds
            item.place(
                aligned(item, ProposedViewSize(bounds.size), in: bounds, alignment),
                Look().turned(inputs.environment.layoutDirection, in: bounds), holder)
        }
        view.mask = holder
    }
}

@frozen
nonisolated public struct _MaskEffect<Mask: View>: ViewModifier {
    public var mask: Mask
    public typealias Body = Never
    @inlinable
    nonisolated public init(mask: Mask) { self.mask = mask }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return masked(body(_Graph(), inputs), modifier.value.mask, .center, inputs) }
}

extension _MaskEffect: Equatable where Mask: Equatable {}

@frozen
nonisolated public struct _MaskAlignmentEffect<Mask: View>: ViewModifier {
    public var alignment: Alignment
    public var mask: Mask
    public typealias Body = Never
    @inlinable
    nonisolated public init(alignment: Alignment, mask: Mask) {
        self.mask = mask
        self.alignment = alignment
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return masked(body(_Graph(), inputs), modifier.value.mask, modifier.value.alignment, inputs)
    }
}

@frozen
nonisolated public struct _BlurEffect: ViewModifier, Animatable, Equatable, Sendable, BitwiseCopyable {
    public var radius: CGFloat
    public var isOpaque: Bool
    public typealias Body = Never

    @inlinable
    nonisolated public init(radius: CGFloat, opaque: Bool) {
        self.radius = radius
        self.isOpaque = opaque
    }
    nonisolated public var animatableData: CGFloat {
        get { return radius }
        set { radius = newValue }
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let radius = moved(modifier.value, inputs, "blur").radius
        let filter = layerFilter("gaussianBlur", ["inputRadius": max(0, radius)])
        return drawingGroup(body(_Graph(), inputs), inputs) { view in
            view.layer.filters = [filter].compactMap { $0 }
            view.isOpaque = modifier.value.isOpaque
        }
    }
}

@frozen
nonisolated public struct _ShadowEffect: EnvironmentalModifier, Equatable {
    public var color: Color
    public var radius: CGFloat
    public var offset: CGSize
    public typealias Body = Never
    public typealias ResolvedModifier = _Resolved
    @inlinable
    nonisolated public init(color: Color, radius: CGFloat, offset: CGSize) {
        self.color = color
        self.radius = radius
        self.offset = offset
    }

    nonisolated public func resolve(in environment: EnvironmentValues) -> _Resolved {
        return _Resolved(color: color.resolve(in: environment), radius: radius, offset: offset)
    }
    public static var _requiresMainThread: Bool { return false }
    @usableFromInline nonisolated var _requiresMainThread: Bool { return false }

    nonisolated public struct _Resolved: ViewModifier, Animatable {
        var color: Color.Resolved
        var radius: CGFloat
        var offset: CGSize
        public typealias Body = Never
        public typealias AnimatableData = AnimatablePair<
            Color.Resolved.AnimatableData, AnimatablePair<CGFloat, CGSize.AnimatableData>
        >
        nonisolated public var animatableData: AnimatableData {
            get { return .init(color.animatableData, .init(radius, offset.animatableData)) }
            set {
                color.animatableData = newValue.first
                (radius, offset.animatableData) = (newValue.second.first, newValue.second.second)
            }
        }

        nonisolated public static func _makeView(
            modifier: _GraphValue<Self>, inputs: _ViewInputs,
            body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
        ) -> _ViewOutputs {
            let shadow = moved(modifier.value, inputs, "shadow")
            return drawingGroup(body(_Graph(), inputs), inputs) { view in
                view.layer.shadowColor = shadow.color.cgColor
                view.layer.shadowOpacity = 1
                view.layer.shadowOffset = shadow.offset
                view.layer.shadowRadius = max(0, shadow.radius)
            }
        }
    }
}

/// The shadow of a shape alone, without the shape.
@frozen
nonisolated public struct _ShadowView<Content: Shape>: View {
    public var shape: Content
    public var effect: _ShadowEffect
    public typealias Body = Never
    @inlinable
    nonisolated public init(shape: Content, effect: _ShadowEffect) {
        self.shape = shape
        self.effect = effect
    }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let (shape, effect) = (view.value.shape, view.value.effect)
        let context = Canvas { context, size in
            context.addFilter(
                .shadow(
                    color: effect.color, radius: effect.radius, x: effect.offset.width, y: effect.offset.height,
                    options: .shadowOnly))
            context.fill(shape.path(in: CGRect(origin: .zero, size: size)), with: .color(.black))
        }
        return make(context, "shadow alone", inputs)
    }
}

/// Parts that count as one, so that their opacity and blending are worked out together.
@frozen
nonisolated public struct _CompositingGroupEffect: ViewModifier, Animatable, Equatable, Sendable, BitwiseCopyable {
    public typealias Body = Never
    public typealias AnimatableData = EmptyAnimatableData
    @inlinable
    nonisolated public init() {}

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return drawingGroup(body(_Graph(), inputs), inputs) { $0.layer.allowsGroupOpacity = true }
    }
}

@frozen
nonisolated public struct _ConditionalCompositingGroupEffect: ViewModifier, Animatable, Equatable, Sendable,
    BitwiseCopyable
{
    public var isEnabled: Bool
    public typealias Body = Never
    public typealias AnimatableData = EmptyAnimatableData
    nonisolated public init(isEnabled: Bool) { self.isEnabled = isEnabled }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        guard modifier.value.isEnabled else { return body(_Graph(), inputs) }
        return _CompositingGroupEffect._makeView(
            modifier: _GraphValue(_CompositingGroupEffect()), inputs: inputs, body: body)
    }
}

/// Parts drawn into one picture.
nonisolated public struct _DrawingGroupEffect: ViewModifier, Equatable {
    nonisolated public var isOpaque: Bool
    nonisolated public var colorMode: ColorRenderingMode
    public typealias Body = Never
    nonisolated public init(opaque: Bool = false, colorMode: ColorRenderingMode = .nonLinear) {
        (isOpaque, self.colorMode) = (opaque, colorMode)
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let effect = modifier.value
        return drawingGroup(body(_Graph(), inputs), inputs) { view in
            view.isOpaque = effect.isOpaque
            view.layer.shouldRasterize = true
            view.layer.rasterizationScale = view.contentScaleFactor
            view.layer.contentsFormat = effect.colorMode == .extendedLinear ? .RGBA16Float : .RGBA8Uint
        }
    }
}

/// Turns a view around where text runs from right to left.
@frozen
nonisolated public struct _FlipForRTLEffect: ViewModifier, Equatable, Sendable, BitwiseCopyable {
    public var isEnabled: Bool
    public typealias Body = Never
    @inlinable
    nonisolated public init(isEnabled: Bool) { self.isEnabled = isEnabled }

    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let isTurned = modifier.value.isEnabled && inputs.environment.layoutDirection == .rightToLeft
        let effect = _ScaleEffect(scale: CGSize(width: isTurned ? -1 : 1, height: 1), anchor: .center)
        return _ScaleEffect._makeView(modifier: _GraphValue(effect), inputs: inputs, body: body)
    }
}

/// Takes the room of a view without showing it.
@frozen
nonisolated public struct _HiddenModifier: ViewModifier, Sendable, BitwiseCopyable {
    public typealias Body = Never
    @inlinable
    nonisolated public init() {}

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(_Graph(), inputs).changing { $0.looking { look, _ in look.opacity = 0 } }
    }
}

extension View {
    nonisolated public func clipShape<Bounds: Shape>(_ shape: Bounds, style: FillStyle = FillStyle()) -> some View {
        return modifier(_ClipEffect(shape: shape, style: style))
    }
    nonisolated public func clipped(antialiased: Bool = false) -> some View {
        return clipShape(Rectangle(), style: FillStyle(antialiased: antialiased))
    }
    nonisolated public func cornerRadius(_ radius: CGFloat, antialiased: Bool = true) -> some View {
        return clipShape(RoundedRectangle(cornerRadius: radius), style: FillStyle(antialiased: antialiased))
    }
    nonisolated public func mask<Mask: View>(_ mask: Mask) -> some View {
        return modifier(_MaskEffect(mask: mask))
    }
    nonisolated public func mask<Mask: View>(alignment: Alignment = .center, @ViewBuilder _ mask: () -> Mask)
        -> some View
    {
        return modifier(_MaskAlignmentEffect(alignment: alignment, mask: mask()))
    }
    nonisolated public func blur(radius: CGFloat, opaque: Bool = false) -> some View {
        return modifier(_BlurEffect(radius: radius, opaque: opaque))
    }
    nonisolated public func border<Style: ShapeStyle>(_ content: Style, width: CGFloat = 1) -> some View {
        return overlay { Rectangle().strokeBorder(content, lineWidth: width, antialiased: false) }
    }
    nonisolated public func shadow(
        color: Color = Color(.sRGBLinear, white: 0, opacity: 0.33), radius: CGFloat, x: CGFloat = 0, y: CGFloat = 0
    ) -> some View {
        return modifier(_ShadowEffect(color: color, radius: radius, offset: CGSize(width: x, height: y)))
    }

    nonisolated public func blendMode(_ blendMode: BlendMode) -> some View {
        return modifier(_BlendModeEffect(blendMode: blendMode))
    }
    nonisolated public func compositingGroup() -> some View { return modifier(_CompositingGroupEffect()) }
    nonisolated public func drawingGroup(opaque: Bool = false, colorMode: ColorRenderingMode = .nonLinear) -> some View
    {
        return modifier(_DrawingGroupEffect(opaque: opaque, colorMode: colorMode))
    }
    nonisolated public func flipsForRightToLeftLayoutDirection(_ enabled: Bool) -> some View {
        return modifier(_FlipForRTLEffect(isEnabled: enabled))
    }
    nonisolated public func hidden() -> some View { return modifier(_HiddenModifier()) }
}
