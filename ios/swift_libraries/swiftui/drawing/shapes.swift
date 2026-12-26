// Lets outlines take their place in a layout and fill or stroke themselves.
//
// Used by program shapes and drawing modifiers.
// Uses Path for geometry and shape styles for paint.
//
// Main parts, in order: shape protocols, drawing calls, common outlines, and insets.

import CoreGraphics
import QuartzCore
import UIKit

public enum ShapeRole: Hashable, Sendable {
    case fill, stroke, separator
}

public enum LayoutDirectionBehavior: Hashable, Sendable {
    case fixed
    case mirrors(in: LayoutDirection)
    public static var mirrors: Self { return .mirrors(in: .rightToLeft) }
}

nonisolated public protocol Shape: Sendable, Animatable, View {
    func path(in rect: CGRect) -> Path
    static var role: ShapeRole { get }
    var layoutDirectionBehavior: LayoutDirectionBehavior { get }
    func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize
}

public protocol InsettableShape: Shape {
    associatedtype InsetShape: InsettableShape
    nonisolated func inset(by amount: CGFloat) -> InsetShape
}

extension Shape {
    nonisolated public static var role: ShapeRole { return .fill }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return .mirrors }
    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize {
        return proposal.replacingUnspecifiedDimensions()
    }

    nonisolated public var body: _ShapeView<Self, ForegroundStyle> {
        return _ShapeView(shape: self, style: ForegroundStyle())
    }

    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return makeBody(view.value, inputs)
    }
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs)) }

    @_disfavoredOverload
    nonisolated public func fill<Style: ShapeStyle>(_ content: Style, style: FillStyle = FillStyle()) -> some View {
        return _ShapeView(shape: self, style: content, fillStyle: style)
    }

    nonisolated public func fill<Style: ShapeStyle>(
        _ content: Style = .foreground, style: FillStyle = FillStyle()
    ) -> _ShapeView<Self, Style> {
        return _ShapeView(shape: self, style: content, fillStyle: style)
    }

    @_disfavoredOverload
    nonisolated public func fill(style: FillStyle = FillStyle()) -> some View {
        return _ShapeView(shape: self, style: ForegroundStyle(), fillStyle: style)
    }

    @_disfavoredOverload
    nonisolated public func stroke<Style: ShapeStyle>(_ content: Style, style: StrokeStyle) -> some View {
        return _ShapeView(shape: _StrokedShape(shape: self, style: style), style: content)
    }

    @_disfavoredOverload
    nonisolated public func stroke<Style: ShapeStyle>(_ content: Style, lineWidth: CGFloat = 1) -> some View {
        return _ShapeView(shape: _StrokedShape(shape: self, style: StrokeStyle(lineWidth: lineWidth)), style: content)
    }

    nonisolated public func stroke(style: StrokeStyle) -> some Shape {
        return _StrokedShape(shape: self, style: style)
    }

    nonisolated public func stroke(lineWidth: CGFloat = 1) -> some Shape {
        return stroke(style: StrokeStyle(lineWidth: lineWidth))
    }
}

extension InsettableShape {
    @_disfavoredOverload
    nonisolated public func strokeBorder<Style: ShapeStyle>(
        _ content: Style, style: StrokeStyle, antialiased: Bool = true
    ) -> some View {
        return _ShapeView(
            shape: _StrokedShape(shape: inset(by: style.lineWidth / 2), style: style),
            style: content, fillStyle: FillStyle(antialiased: antialiased))
    }

    @_disfavoredOverload
    nonisolated public func strokeBorder<Style: ShapeStyle>(
        _ content: Style, lineWidth: CGFloat = 1, antialiased: Bool = true
    ) -> some View {
        return strokeBorder(content, style: StrokeStyle(lineWidth: lineWidth), antialiased: antialiased)
    }

    @_disfavoredOverload
    nonisolated public func strokeBorder(style: StrokeStyle, antialiased: Bool = true) -> some View {
        return strokeBorder(ForegroundStyle(), style: style, antialiased: antialiased)
    }

    @_disfavoredOverload
    nonisolated public func strokeBorder(lineWidth: CGFloat = 1, antialiased: Bool = true) -> some View {
        return strokeBorder(ForegroundStyle(), lineWidth: lineWidth, antialiased: antialiased)
    }
}

nonisolated public protocol ShapeView<Content>: View {
    associatedtype Content: Shape
    var shape: Content { get }
}

@frozen
nonisolated public struct _ShapeView<Content: Shape, Style: ShapeStyle>: ShapeView {
    public var shape: Content
    public var style: Style
    public var fillStyle: FillStyle

    public init(shape: Content, style: Style, fillStyle: FillStyle = FillStyle()) {
        (self.shape, self.style, self.fillStyle) = (shape, style, fillStyle)
    }

    public typealias Body = Never

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return Style._makeView(view: view, inputs: inputs)
    }
}

@frozen
public struct Rectangle: InsettableShape {
    public init() {}
    nonisolated public func path(in rect: CGRect) -> Path { return Path(rect) }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }
    nonisolated public func inset(by amount: CGFloat) -> some InsettableShape {
        return InsetOutline(base: self, amount: amount)
    }
}

@frozen
public struct Ellipse: InsettableShape {
    public init() {}
    nonisolated public func path(in rect: CGRect) -> Path { return Path(ellipseIn: rect) }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }
    nonisolated public func inset(by amount: CGFloat) -> some InsettableShape {
        return InsetOutline(base: self, amount: amount)
    }
}

@frozen
public struct Circle: InsettableShape {
    public init() {}
    nonisolated public func path(in rect: CGRect) -> Path {
        let size = min(rect.size.width, rect.size.height)
        return Path(ellipseIn: CGRect(rect.middle.x - size / 2, rect.middle.y - size / 2, size, size))
    }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }
    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize {
        let side = min(proposal.width ?? proposal.height ?? 10, proposal.height ?? proposal.width ?? 10)
        return CGSize(width: side, height: side)
    }
    nonisolated public func inset(by amount: CGFloat) -> some InsettableShape {
        return InsetOutline(base: self, amount: amount)
    }
}

@frozen
public struct Capsule: InsettableShape {
    public var style: RoundedCornerStyle
    public init(style: RoundedCornerStyle = .continuous) { self.style = style }
    nonisolated public func path(in rect: CGRect) -> Path {
        return Path(roundedRect: rect, cornerRadius: min(rect.size.width, rect.size.height) / 2, style: style)
    }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }
    nonisolated public func inset(by amount: CGFloat) -> some InsettableShape {
        return InsetOutline(base: self, amount: amount)
    }
}

@frozen
public struct RoundedRectangle: InsettableShape {
    public var cornerSize: CGSize
    public var style: RoundedCornerStyle

    public init(cornerSize: CGSize, style: RoundedCornerStyle = .continuous) {
        (self.cornerSize, self.style) = (cornerSize, style)
    }
    public init(cornerRadius: CGFloat, style: RoundedCornerStyle = .continuous) {
        self.init(cornerSize: CGSize(width: cornerRadius, height: cornerRadius), style: style)
    }

    nonisolated public func path(in rect: CGRect) -> Path {
        return Path(roundedRect: rect, cornerSize: cornerSize, style: style)
    }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }
    nonisolated public func inset(by amount: CGFloat) -> some InsettableShape {
        return InsetOutline(base: self, amount: amount) { shape, inset in
            return RoundedRectangle(
                cornerSize: CGSize(width: shape.cornerSize.width - inset, height: shape.cornerSize.height - inset),
                style: shape.style)
        }
    }
    nonisolated public var animatableData: CGSize.AnimatableData {
        get { return cornerSize.animatableData }
        set { cornerSize.animatableData = newValue }
    }
}

@frozen
public struct UnevenRoundedRectangle: InsettableShape {
    public var cornerRadii: RectangleCornerRadii
    public var style: RoundedCornerStyle

    public init(cornerRadii: RectangleCornerRadii, style: RoundedCornerStyle = .continuous) {
        (self.cornerRadii, self.style) = (cornerRadii, style)
    }
    public init(
        topLeadingRadius: CGFloat = 0, bottomLeadingRadius: CGFloat = 0, bottomTrailingRadius: CGFloat = 0,
        topTrailingRadius: CGFloat = 0, style: RoundedCornerStyle = .continuous
    ) {
        self.init(
            cornerRadii: RectangleCornerRadii(
                topLeading: topLeadingRadius, bottomLeading: bottomLeadingRadius,
                bottomTrailing: bottomTrailingRadius, topTrailing: topTrailingRadius), style: style)
    }

    nonisolated public func path(in rect: CGRect) -> Path {
        return Path(roundedRect: rect, cornerRadii: cornerRadii, style: style)
    }

    nonisolated public func inset(by amount: CGFloat) -> some InsettableShape {
        return InsetOutline(base: self, amount: amount) { shape, inset in
            let corners = shape.cornerRadii
            return UnevenRoundedRectangle(
                topLeadingRadius: corners.topLeading - inset, bottomLeadingRadius: corners.bottomLeading - inset,
                bottomTrailingRadius: corners.bottomTrailing - inset, topTrailingRadius: corners.topTrailing - inset,
                style: shape.style)
        }
    }

    nonisolated public var animatableData: RectangleCornerRadii.AnimatableData {
        get { return cornerRadii.animatableData }
        set { cornerRadii.animatableData = newValue }
    }
}

extension Path: Shape {
    nonisolated public func path(in _: CGRect) -> Path { return self }
}

private struct InsetOutline<Base: Shape>: InsettableShape {
    var base: Base
    var amount: CGFloat
    var adjust: @Sendable (Base, CGFloat) -> Base = { base, _ in base }

    nonisolated static var role: ShapeRole { return Base.role }
    nonisolated var layoutDirectionBehavior: LayoutDirectionBehavior { return base.layoutDirectionBehavior }

    nonisolated func path(in rect: CGRect) -> Path {
        let width = rect.size.width - amount * 2
        let height = rect.size.height - amount * 2
        guard width >= 0, height >= 0 else { return Path() }
        return adjust(base, amount).path(in: CGRect(rect.left + amount, rect.top + amount, width, height))
    }

    nonisolated func inset(by amount: CGFloat) -> Self {
        return Self(base: base, amount: self.amount + amount, adjust: adjust)
    }

    nonisolated var animatableData: AnimatablePair<Base.AnimatableData, CGFloat> {
        get { return .init(base.animatableData, amount) }
        set { (base.animatableData, amount) = (newValue.first, newValue.second) }
    }
}
