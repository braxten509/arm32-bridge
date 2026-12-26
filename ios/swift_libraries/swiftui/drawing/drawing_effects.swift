// Applies clipping, masking and color effects to a finished group of views.
//
// Used by drawing modifiers and effects that change a view's color.
// Uses the layout group, Core Animation and Core Image filters.
//
// Main parts, in order: color matrices, grouping, clipping, and view effects.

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

private struct LayerEffect: ViewModifier {
    let update: (PartsView, _ViewInputs) -> Void
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return drawingGroup(body(_Graph(), inputs), inputs) { view in modifier.value.update(view, inputs) }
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

private struct DrawingMask<Mask: View>: ViewModifier {
    let mask: Mask
    let alignment: Alignment
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let foreground = body(_Graph(), inputs)
        let mask = make(value.mask, "mask content", inputs)
        return drawingGroup(foreground, inputs) { view in
            let holder = inputs.node.kept["mask parts"] as? PartsView ?? PartsView()
            inputs.node.kept["mask parts"] = holder
            holder.frame = view.bounds
            let item = layered(mask.items(), value.alignment)
            holder.arrange {
                let bounds = holder.bounds
                item.place(
                    aligned(item, ProposedViewSize(bounds.size), in: bounds, value.alignment),
                    Look().turned(inputs.environment.layoutDirection, in: bounds), holder)
            }
            view.mask = holder
        }
    }
}

@frozen
nonisolated public struct _BlurEffect: ViewModifier, Animatable, Equatable {
    public var radius: CGFloat
    public var isOpaque: Bool
    public typealias Body = Never

    public init(radius: CGFloat, opaque: Bool) { (self.radius, isOpaque) = (radius, opaque) }
    public var animatableData: CGFloat {
        get { return radius }
        set { radius = newValue }
    }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let radius = moved(modifier.value, inputs, "blur").radius
        let filter = CIFilter(name: "CIGaussianBlur", parameters: ["inputRadius": max(0, radius)])
        return drawingGroup(body(_Graph(), inputs), inputs) { view in
            view.layer.setValue(filter.map { [$0] } ?? [], forKey: "filters")
            view.isOpaque = modifier.value.isOpaque
        }
    }
}

private struct DrawingShadow: ViewModifier {
    var color: Color
    var radius: CGFloat
    var offset: CGSize
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let effect = modifier.value
        let color = moved(effect.color.resolve(in: inputs.environment), inputs, "shadow color")
        let motion = moved(ShadowMotion(radius: effect.radius, offset: effect.offset), inputs, "shadow shape")
        return drawingGroup(body(_Graph(), inputs), inputs) { view in
            view.layer.shadowColor = color.cgColor
            view.layer.shadowOpacity = 1
            view.layer.shadowOffset = motion.offset
            view.layer.shadowRadius = max(0, motion.radius)
        }
    }
}

private struct ShadowMotion: Animatable {
    var radius: CGFloat
    var offset: CGSize

    var animatableData: AnimatablePair<CGFloat, CGSize.AnimatableData> {
        get { return .init(radius, offset.animatableData) }
        set { (radius, offset.animatableData) = (newValue.first, newValue.second) }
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
        return modifier(DrawingMask(mask: mask, alignment: .center))
    }
    nonisolated public func mask<Mask: View>(alignment: Alignment = .center, @ViewBuilder _ mask: () -> Mask)
        -> some View
    {
        return modifier(DrawingMask(mask: mask(), alignment: alignment))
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
        return modifier(DrawingShadow(color: color, radius: radius, offset: CGSize(width: x, height: y)))
    }

    nonisolated public func blendMode(_ blendMode: BlendMode) -> some View {
        return modifier(_BlendModeEffect(blendMode: blendMode))
    }
    nonisolated public func compositingGroup() -> some View {
        return modifier(LayerEffect { view, _ in view.layer.allowsGroupOpacity = true })
    }
    nonisolated public func drawingGroup(opaque: Bool = false, colorMode: ColorRenderingMode = .nonLinear) -> some View
    {
        return modifier(
            LayerEffect { view, _ in
                view.isOpaque = opaque
                view.layer.shouldRasterize = true
                view.layer.rasterizationScale = view.contentScaleFactor
                view.layer.contentsFormat = colorMode == .extendedLinear ? .RGBA16Float : .RGBA8Uint
            })
    }

    nonisolated private func drawingFilter(_ filter: @escaping (_ViewInputs) -> CIFilter?) -> some View {
        return modifier(
            LayerEffect { view, inputs in
                view.layer.setValue(filter(inputs).map { [$0] } ?? [], forKey: "filters")
            })
    }
    nonisolated public func brightness(_ amount: Double) -> some View {
        return drawingFilter { _ in CIFilter(name: "CIColorControls", parameters: ["inputBrightness": amount]) }
    }
    nonisolated public func contrast(_ amount: Double) -> some View {
        return drawingFilter { _ in CIFilter(name: "CIColorControls", parameters: ["inputContrast": amount]) }
    }
    nonisolated public func saturation(_ amount: Double) -> some View {
        return drawingFilter { _ in CIFilter(name: "CIColorControls", parameters: ["inputSaturation": amount]) }
    }
    nonisolated public func grayscale(_ amount: Double) -> some View {
        return saturation(1 - min(1, max(0, amount)))
    }
    nonisolated public func hueRotation(_ angle: Angle) -> some View {
        return drawingFilter { _ in CIFilter(name: "CIHueAdjust", parameters: ["inputAngle": angle.radians]) }
    }
    nonisolated public func colorInvert() -> some View {
        return drawingFilter { _ in CIFilter(name: "CIColorInvert") }
    }
    nonisolated public func luminanceToAlpha() -> some View {
        return drawingFilter { _ in CIFilter(name: "CIMaskToAlpha") }
    }
    nonisolated public func colorMultiply(_ color: Color) -> some View {
        return drawingFilter { inputs in
            let color = moved(color.resolve(in: inputs.environment), inputs, "multiply color")
            var matrix = ColorMatrix()
            (matrix.r1, matrix.g2, matrix.b3, matrix.a4) = (color.red, color.green, color.blue, color.opacity)
            return matrix.filter()
        }
    }
}
