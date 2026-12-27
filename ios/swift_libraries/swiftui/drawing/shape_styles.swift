// Resolves a shape's paint using the settings around it.
//
// Used by shapes, canvas drawing and view style modifiers.
// Uses colors, UIKit materials and Core Graphics drawing.
//
// Main parts, in order: style protocol and rendering, type erasure, named styles, and style changes.

import CoreGraphics
import QuartzCore
import UIKit

public protocol ShapeStyle: Sendable {
    associatedtype Resolved: ShapeStyle = Never
    func resolve(in environment: EnvironmentValues) -> Resolved
    func _apply(to shape: inout _ShapeStyle_Shape)
    static func _apply(to type: inout _ShapeStyle_ShapeType)
    static func _makeView<Content: Shape>(
        view: _GraphValue<_ShapeView<Content, Self>>, inputs: _ViewInputs
    ) -> _ViewOutputs
}

public struct _ShapeStyle_Shape {
    var environment: EnvironmentValues
    var level = 0
    var depth = 0
    var paint = ShapePaint()
}

public struct _ShapeStyle_ShapeType {}

struct ShapePaint {
    var color: Color.Resolved?
    var material: UIBlurEffect.Style?
    var draw: ((CGContext, CGRect) -> Void)?
    var opacity: Double = 1
    var mode = BlendMode.normal
    var shadow: ShadowStyle?
    var rectangle: CGRect?
}

extension ShapeStyle {
    public func _apply(to shape: inout _ShapeStyle_Shape) {
        guard shape.depth < 32 else { return }
        shape.depth += 1
        defer { shape.depth -= 1 }
        resolve(in: shape.environment)._apply(to: &shape)
    }

    public static func _apply(to type: inout _ShapeStyle_ShapeType) {}

    func paint(in environment: EnvironmentValues, level: Int = 0) -> ShapePaint {
        var target = _ShapeStyle_Shape(environment: environment, level: level)
        _apply(to: &target)
        return target.paint
    }

    public static func _makeView<Content: Shape>(
        view: _GraphValue<_ShapeView<Content, Self>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return makeShapeDrawing(view, inputs)
    }
}

nonisolated func makeShapeDrawing<Outline: Shape, Style: ShapeStyle>(
    _ view: _GraphValue<_ShapeView<Outline, Style>>, _ inputs: _ViewInputs
) -> _ViewOutputs {
    return onMain {
        let drawing = inputs.node.kept["shape view"] as? OutlineView ?? OutlineView()
        inputs.node.kept["shape view"] = drawing
        let content = moved(view.value.shape, inputs, "shape")
        var paint = view.value.style.paint(in: inputs.environment)
        if let color = paint.color {
            paint.color = moved(color, inputs, "paint color")
        }
        paint.opacity = moved(OpacityValue(amount: paint.opacity), inputs, "paint opacity").amount
        drawing.update = { [weak drawing] bounds in
            let path: Path
            if let relative = content as? any ContainerDrawingShape,
                let container = inputs.environment.drawingContainer, container.spot.isKnown, let drawing
            {
                let outer = container.spot.onScreen(CGRect(origin: .zero, size: container.spot.rectangle.size))
                path = relative.path(
                    in: bounds, container: container, containerBounds: drawing.convert(outer, from: nil))
            } else {
                path = content.path(in: bounds)
            }
            if case let .mirrors(direction) = content.layoutDirectionBehavior,
                direction == inputs.environment.layoutDirection
            {
                return path.applying(.init(stretching: -1, 1).then(.init(moving: bounds.left + bounds.right, 0)))
            }
            return path
        }
        drawing.paint = paint
        drawing.fill = view.value.fillStyle
        drawing.refresh()
        return _ViewOutputs { [.showing(drawing, inputs, size: content.sizeThatFits(_:))] }
    }
}

extension ShapeStyle where Self: View, Body == _ShapeView<Rectangle, Self> {
    public var body: _ShapeView<Rectangle, Self> { return _ShapeView(shape: Rectangle(), style: self) }
}

extension ShapeStyle where Resolved == Never {
    public func resolve(in environment: EnvironmentValues) -> Never {
        fatalError("This style draws directly")
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) {}
}

extension Never: ShapeStyle {}

private struct OpacityValue: Animatable {
    var amount: Double
    var animatableData: Double {
        get { return amount }
        set { amount = newValue }
    }
}

private final class OutlineView: UIView {
    let outline = CAShapeLayer()
    let materialMask = CAShapeLayer()
    var materialView: UIVisualEffectView?
    var update: (CGRect) -> Path = { _ in Path() }
    var paint = ShapePaint()
    var fill = FillStyle()

    override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false
        isUserInteractionEnabled = false
        contentMode = .redraw
        layer.addSublayer(outline)
    }

    required init?(coder: NSCoder) { fatalError("Outlines are made by shapes") }

    override func layoutSubviews() {
        super.layoutSubviews()
        refresh()
    }

    func refresh() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        let path = update(bounds).cgPath
        let color = paint.color
        let shadow = paint.shadow
        outline.frame = bounds
        outline.path = path
        outline.fillColor = color?.cgColor
        outline.fillRule = fill.isEOFilled ? .evenOdd : .nonZero
        outline.opacity = Float(min(1, max(0, paint.opacity)))
        outline.isHidden = color == nil || shadow?.isInner == true
        layer.compositingFilter = paint.mode.filterName
        layer.shadowPath = shadow?.isInner == false ? path : nil
        layer.shadowColor = shadow?.color.resolve(in: shadow?.environment ?? EnvironmentValues()).cgColor
        layer.shadowOpacity = shadow?.isInner == false ? 1 : 0
        layer.shadowOffset = shadow?.offset ?? .zero
        layer.shadowRadius = shadow?.radius ?? 0
        if let material = paint.material {
            let view = materialView ?? UIVisualEffectView(effect: nil)
            if materialView == nil {
                materialView = view
                addSubview(view)
            }
            view.effect = UIBlurEffect(style: material)
            view.frame = bounds
            view.alpha = CGFloat(paint.opacity)
            materialMask.frame = view.bounds
            materialMask.path = path
            materialMask.fillRule = outline.fillRule
            view.layer.mask = materialMask
        } else if let materialView {
            materialView.removeFromSuperview()
            self.materialView = nil
        }
        setNeedsDisplay()
    }

    override func draw(_ rect: CGRect) {
        guard paint.draw != nil || paint.shadow?.isInner == true, let context = UIGraphicsGetCurrentContext() else {
            return
        }
        paint.fill(update(bounds), inside: bounds, style: fill, in: context)
    }
}

extension ShapePaint {
    func fill(
        _ path: Path, inside bounds: CGRect, style: FillStyle, in context: CGContext,
        blend: CGBlendMode? = nil
    ) {
        context.saveGState()
        defer { context.restoreGState() }
        context.setShouldAntialias(style.isAntialiased)
        context.setAlpha(CGFloat(min(1, max(0, opacity))))
        context.setBlendMode(blend ?? mode.coreGraphics)
        if let shadow, !shadow.isInner {
            let color = shadow.color.resolve(in: shadow.environment).cgColor
            context.setShadow(offset: shadow.offset, blur: shadow.radius, color: color)
        }
        let winding: CGPathFillRule = style.isEOFilled ? .evenOdd : .winding
        context.addPath(path.cgPath)
        if let color, shadow?.isInner != true {
            context.setFillColor(color.cgColor)
            context.fillPath(using: winding)
            return
        }
        context.clip(using: winding)
        if let color {
            context.setFillColor(color.cgColor)
            context.fill(bounds)
        }
        draw?(context, rectangle ?? bounds)
        if let shadow, shadow.isInner {
            let outside = CGMutablePath()
            let space = max(shadow.radius * 4, abs(shadow.offset.width) + abs(shadow.offset.height)) + 1
            outside.addRect(
                CGRect(
                    bounds.left - space, bounds.top - space,
                    bounds.size.width + 2 * space, bounds.size.height + 2 * space))
            outside.addPath(path.cgPath)
            let color = shadow.color.resolve(in: shadow.environment).cgColor
            context.setShadow(offset: shadow.offset, blur: shadow.radius, color: color)
            context.setFillColor(color)
            context.addPath(outside)
            context.fillPath(using: .evenOdd)
        }
    }
}

@usableFromInline
package class AnyShapeStyleBox: @unchecked Sendable {
    let apply: (inout _ShapeStyle_Shape) -> Void
    let value: Any
    init<Style: ShapeStyle>(_ style: Style) {
        apply = { style._apply(to: &$0) }
        value = style
    }
}

@frozen
public struct AnyShapeStyle: ShapeStyle {
    @usableFromInline
    @frozen
    package struct Storage: Equatable {
        var box: AnyShapeStyleBox

        @usableFromInline
        package static func == (first: Storage, second: Storage) -> Bool {
            return first.box === second.box
        }
    }

    package var storage: Storage
    public init<Style: ShapeStyle>(_ style: Style) { storage = Storage(box: AnyShapeStyleBox(style)) }
    public func _apply(to shape: inout _ShapeStyle_Shape) { storage.box.apply(&shape) }
}

extension Color: ShapeStyle {
    public func _apply(to shape: inout _ShapeStyle_Shape) { shape.paint.color = resolve(in: shape.environment) }
}

extension Color.Resolved: ShapeStyle, Animatable {
    public typealias AnimatableData = AnimatablePair<Float, AnimatablePair<Float, AnimatablePair<Float, Float>>>
    public var animatableData: AnimatableData {
        get { return .init(linearRed, .init(linearGreen, .init(linearBlue, opacity))) }
        set {
            (linearRed, linearGreen) = (newValue.first, newValue.second.first)
            (linearBlue, opacity) = (newValue.second.second.first, newValue.second.second.second)
        }
    }

    public func _apply(to shape: inout _ShapeStyle_Shape) { shape.paint.color = self }
}

@frozen
public struct ForegroundStyle: ShapeStyle {
    public init() {}
    public func _apply(to shape: inout _ShapeStyle_Shape) { resolveForeground(&shape) }
}

@frozen
public struct BackgroundStyle: ShapeStyle {
    public init() {}
    public func _apply(to shape: inout _ShapeStyle_Shape) {
        let environment = shape.environment
        if let style = environment.drawingBackground {
            shape.environment.drawingBackground = nil
            style._apply(to: &shape)
            shape.environment = environment
        } else {
            let layers: [UIColor] = [.systemBackground, .secondarySystemBackground, .tertiarySystemBackground]
            Color(uiColor: layers[min(environment[BackgroundLayerKey.self], 2)])._apply(to: &shape)
        }
    }
}

@frozen
public struct HierarchicalShapeStyle: ShapeStyle {
    package var id: UInt32
    public static let primary = Self(id: 0)
    public static let secondary = Self(id: 1)
    public static let tertiary = Self(id: 2)
    public static let quaternary = Self(id: 3)
    public static let quinary = Self(id: 4)

    public func _apply(to shape: inout _ShapeStyle_Shape) {
        let former = shape.level
        shape.level += Int(id)
        resolveForeground(&shape)
        shape.level = former
    }
}

public struct TintShapeStyle: ShapeStyle {
    public init() {}
    public func _apply(to shape: inout _ShapeStyle_Shape) {
        let environment = shape.environment
        shape.environment.drawingTint = nil
        (environment.drawingTint ?? AnyShapeStyle(Color.accentColor))._apply(to: &shape)
        shape.environment = environment
    }
}

public struct SeparatorShapeStyle: ShapeStyle {
    public init() {}
    public func _apply(to shape: inout _ShapeStyle_Shape) { Color(uiColor: .separator)._apply(to: &shape) }
}

extension ShapeStyle where Self == ForegroundStyle {
    public static var foreground: ForegroundStyle { return ForegroundStyle() }
}
extension ShapeStyle where Self == BackgroundStyle {
    public static var background: BackgroundStyle { return BackgroundStyle() }
}
extension ShapeStyle where Self == TintShapeStyle {
    public static var tint: TintShapeStyle { return TintShapeStyle() }
}
extension ShapeStyle where Self == SeparatorShapeStyle {
    public static var separator: SeparatorShapeStyle { return SeparatorShapeStyle() }
}
extension ShapeStyle where Self == Color {
    public static var link: Color { return Color(uiColor: .link) }
    public static var placeholder: Color { return Color(uiColor: .placeholderText) }
}
extension ShapeStyle where Self == HierarchicalShapeStyle {
    public static var primary: Self { return HierarchicalShapeStyle.primary }
    public static var secondary: Self { return HierarchicalShapeStyle.secondary }
    public static var tertiary: Self { return HierarchicalShapeStyle.tertiary }
    public static var quaternary: Self { return HierarchicalShapeStyle.quaternary }
    public static var quinary: Self { return HierarchicalShapeStyle.quinary }
}

private func resolveForeground(_ target: inout _ShapeStyle_Shape) {
    let environment = target.environment
    let styles = environment.drawingForeground
    let level = max(0, min(target.level, 4))
    let attenuations: [Double] = [1, 0.6, 0.3, 0.18, 0.12]
    if !styles.isEmpty {
        let index = min(styles.count - 1, level)
        target.environment.drawingForeground = []
        target.level = 0
        styles[index]._apply(to: &target)
        target.paint.opacity *= attenuations[level - index]
        target.level = level
        target.environment = environment
    } else {
        let colors: [UIColor] = [.label, .secondaryLabel, .tertiaryLabel, .quaternaryLabel, .quaternaryLabel]
        Color(uiColor: colors[level])._apply(to: &target)
        if level == 4 { target.paint.opacity *= 0.65 }
    }
}

public struct ShadowStyle: Equatable, @unchecked Sendable {
    let color: Color
    let radius: CGFloat
    let offset: CGSize
    let isInner: Bool
    var environment = EnvironmentValues()

    public static func == (first: Self, second: Self) -> Bool {
        return first.color == second.color && first.radius == second.radius && first.offset == second.offset
            && first.isInner == second.isInner
    }

    public static func drop(
        color: Color = .init(.sRGBLinear, white: 0, opacity: 0.33), radius: CGFloat, x: CGFloat = 0, y: CGFloat = 0
    ) -> ShadowStyle {
        return ShadowStyle(color: color, radius: max(0, radius), offset: CGSize(width: x, height: y), isInner: false)
    }

    public static func inner(
        color: Color = .init(.sRGBLinear, white: 0, opacity: 0.55), radius: CGFloat, x: CGFloat = 0, y: CGFloat = 0
    ) -> ShadowStyle {
        return ShadowStyle(color: color, radius: max(0, radius), offset: CGSize(width: x, height: y), isInner: true)
    }
}

extension ShapeStyle {
    public func opacity(_ opacity: Double) -> some ShapeStyle {
        return _OpacityShapeStyle(style: self, opacity: Float(opacity))
    }
    public func blendMode(_ mode: BlendMode) -> some ShapeStyle {
        return _BlendModeShapeStyle(style: self, blendMode: mode)
    }
    public func `in`(_ rect: CGRect) -> some ShapeStyle {
        return _AnchoredShapeStyle(style: self, bounds: rect)
    }
    public func shadow(_ style: ShadowStyle) -> some ShapeStyle {
        return _ShadowShapeStyle(style: self, shadowStyle: style)
    }
}
