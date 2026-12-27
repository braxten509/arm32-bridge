// Changes a shape without moving the room it lives in.
//
// Used by shape transforms, trim, stroke and type erasure.
// Uses paths for the changed geometry and animatable values for motion.
//
// Main parts, in order: public shape transforms, transformed outlines, and erased shapes.

import CoreGraphics

extension Shape {
    nonisolated public func offset(_ offset: CGSize) -> OffsetShape<Self> {
        return OffsetShape(shape: self, offset: offset)
    }
    nonisolated public func offset(_ offset: CGPoint) -> OffsetShape<Self> {
        return self.offset(x: offset.x, y: offset.y)
    }
    nonisolated public func offset(x: CGFloat = 0, y: CGFloat = 0) -> OffsetShape<Self> {
        return offset(CGSize(width: x, height: y))
    }
    nonisolated public func scale(_ scale: CGFloat, anchor: UnitPoint = .center) -> ScaledShape<Self> {
        return self.scale(x: scale, y: scale, anchor: anchor)
    }
    nonisolated public func scale(x: CGFloat = 1, y: CGFloat = 1, anchor: UnitPoint = .center) -> ScaledShape<Self> {
        return ScaledShape(shape: self, scale: CGSize(width: x, height: y), anchor: anchor)
    }
    nonisolated public func rotation(_ angle: Angle, anchor: UnitPoint = .center) -> RotatedShape<Self> {
        return RotatedShape(shape: self, angle: angle, anchor: anchor)
    }
    nonisolated public func transform(_ transform: CGAffineTransform) -> TransformedShape<Self> {
        return TransformedShape(shape: self, transform: transform)
    }
    nonisolated public func trim(from startFraction: CGFloat = 0, to endFraction: CGFloat = 1) -> some Shape {
        return _TrimmedShape(shape: self, startFraction: startFraction, endFraction: endFraction)
    }
    nonisolated public func size(_ size: CGSize) -> some Shape { return _SizedShape(shape: self, size: size) }
    nonisolated public func size(_ size: CGSize, anchor: UnitPoint) -> some Shape {
        return SizedOutline(shape: self, size: size, anchor: anchor)
    }
    nonisolated public func size(width: CGFloat, height: CGFloat) -> some Shape {
        return size(CGSize(width: width, height: height))
    }
    nonisolated public func size(width: CGFloat, height: CGFloat, anchor: UnitPoint) -> some Shape {
        return size(CGSize(width: width, height: height), anchor: anchor)
    }
}

private func anchored(_ transform: CGAffineTransform, _ point: CGPoint) -> CGAffineTransform {
    return CGAffineTransform(moving: -point.x, -point.y).then(transform).then(.init(moving: point.x, point.y))
}

@frozen
public struct OffsetShape<Content: Shape>: Shape {
    public var shape: Content
    public var offset: CGSize
    public init(shape: Content, offset: CGSize) { (self.shape, self.offset) = (shape, offset) }
    nonisolated public func path(in rect: CGRect) -> Path {
        return shape.path(in: rect).offsetBy(dx: offset.width, dy: offset.height)
    }
    nonisolated public static var role: ShapeRole { return Content.role }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return shape.layoutDirectionBehavior }
    public typealias AnimatableData = AnimatablePair<Content.AnimatableData, CGSize.AnimatableData>
    nonisolated public var animatableData: AnimatableData {
        get { return .init(shape.animatableData, offset.animatableData) }
        set { (shape.animatableData, offset.animatableData) = (newValue.first, newValue.second) }
    }
}

extension OffsetShape: InsettableShape where Content: InsettableShape {
    nonisolated public func inset(by amount: CGFloat) -> OffsetShape<Content.InsetShape> {
        return OffsetShape<Content.InsetShape>(shape: shape.inset(by: amount), offset: offset)
    }
}

@frozen
public struct ScaledShape<Content: Shape>: Shape {
    public var shape: Content
    public var scale: CGSize
    public var anchor: UnitPoint
    public init(shape: Content, scale: CGSize, anchor: UnitPoint = .center) {
        (self.shape, self.scale, self.anchor) = (shape, scale, anchor)
    }
    nonisolated public func path(in rect: CGRect) -> Path {
        return shape.path(in: rect).applying(
            anchored(.init(stretching: scale.width, scale.height), anchor.point(in: rect)))
    }
    nonisolated public static var role: ShapeRole { return Content.role }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return shape.layoutDirectionBehavior }
    public typealias AnimatableData =
        AnimatablePair<Content.AnimatableData, AnimatablePair<CGSize.AnimatableData, UnitPoint.AnimatableData>>
    nonisolated public var animatableData: AnimatableData {
        get { return .init(shape.animatableData, .init(scale.animatableData, anchor.animatableData)) }
        set {
            shape.animatableData = newValue.first
            (scale.animatableData, anchor.animatableData) = (newValue.second.first, newValue.second.second)
        }
    }
}

@frozen
public struct RotatedShape<Content: Shape>: Shape {
    public var shape: Content
    public var angle: Angle
    public var anchor: UnitPoint
    public init(shape: Content, angle: Angle, anchor: UnitPoint = .center) {
        (self.shape, self.angle, self.anchor) = (shape, angle, anchor)
    }
    nonisolated public func path(in rect: CGRect) -> Path {
        return shape.path(in: rect).applying(anchored(.init(turning: angle.radians), anchor.point(in: rect)))
    }
    nonisolated public static var role: ShapeRole { return Content.role }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return shape.layoutDirectionBehavior }
    public typealias AnimatableData =
        AnimatablePair<Content.AnimatableData, AnimatablePair<Angle.AnimatableData, UnitPoint.AnimatableData>>
    nonisolated public var animatableData: AnimatableData {
        get { return .init(shape.animatableData, .init(angle.animatableData, anchor.animatableData)) }
        set {
            shape.animatableData = newValue.first
            (angle.animatableData, anchor.animatableData) = (newValue.second.first, newValue.second.second)
        }
    }
}

extension RotatedShape: InsettableShape where Content: InsettableShape {
    nonisolated public func inset(by amount: CGFloat) -> RotatedShape<Content.InsetShape> {
        return RotatedShape<Content.InsetShape>(shape: shape.inset(by: amount), angle: angle, anchor: anchor)
    }
}

@frozen
public struct TransformedShape<Content: Shape>: Shape {
    public var shape: Content
    public var transform: CGAffineTransform
    public init(shape: Content, transform: CGAffineTransform) { (self.shape, self.transform) = (shape, transform) }
    nonisolated public func path(in rect: CGRect) -> Path { return shape.path(in: rect).applying(transform) }
    nonisolated public static var role: ShapeRole { return Content.role }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return shape.layoutDirectionBehavior }
    nonisolated public var animatableData: Content.AnimatableData {
        get { return shape.animatableData }
        set { shape.animatableData = newValue }
    }
}

@frozen
public struct _TrimmedShape<Content: Shape>: Shape {
    public var shape: Content
    public var startFraction: CGFloat
    public var endFraction: CGFloat
    public init(shape: Content, startFraction: CGFloat, endFraction: CGFloat) {
        (self.shape, self.startFraction, self.endFraction) = (shape, startFraction, endFraction)
    }
    nonisolated public func path(in rect: CGRect) -> Path {
        return shape.path(in: rect).trimmedPath(from: startFraction, to: endFraction)
    }
    nonisolated public static var role: ShapeRole { return Content.role }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return shape.layoutDirectionBehavior }
    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize { return shape.sizeThatFits(proposal) }
    nonisolated public var animatableData: AnimatablePair<Content.AnimatableData, AnimatablePair<CGFloat, CGFloat>> {
        get { return .init(shape.animatableData, .init(startFraction, endFraction)) }
        set {
            shape.animatableData = newValue.first
            (startFraction, endFraction) = (newValue.second.first, newValue.second.second)
        }
    }
}

@frozen
public struct _StrokedShape<Content: Shape>: Shape {
    public var shape: Content
    public var style: StrokeStyle
    public init(shape: Content, style: StrokeStyle) { (self.shape, self.style) = (shape, style) }
    nonisolated public func path(in rect: CGRect) -> Path { return shape.path(in: rect).strokedPath(style) }
    nonisolated public static var role: ShapeRole { return .stroke }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return shape.layoutDirectionBehavior }
    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize { return shape.sizeThatFits(proposal) }
    nonisolated public var animatableData: AnimatablePair<Content.AnimatableData, StrokeStyle.AnimatableData> {
        get { return .init(shape.animatableData, style.animatableData) }
        set { (shape.animatableData, style.animatableData) = (newValue.first, newValue.second) }
    }
}

@frozen
public struct _SizedShape<Content: Shape>: Shape {
    public var shape: Content
    public var size: CGSize

    public init(shape: Content, size: CGSize) { (self.shape, self.size) = (shape, size) }

    nonisolated public static var role: ShapeRole { return Content.role }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return shape.layoutDirectionBehavior }
    nonisolated public func path(in rect: CGRect) -> Path {
        return shape.path(in: CGRect(origin: rect.origin, size: size))
    }
    nonisolated public var animatableData: AnimatablePair<Content.AnimatableData, CGSize.AnimatableData> {
        get { return .init(shape.animatableData, size.animatableData) }
        set { (shape.animatableData, size.animatableData) = (newValue.first, newValue.second) }
    }
}

private struct SizedOutline<Content: Shape>: Shape {
    var shape: Content
    var size: CGSize
    var anchor: UnitPoint

    nonisolated static var role: ShapeRole { return Content.role }
    nonisolated var layoutDirectionBehavior: LayoutDirectionBehavior { return shape.layoutDirectionBehavior }
    nonisolated func path(in rect: CGRect) -> Path {
        let point = anchor.point(
            in: CGRect(rect.left, rect.top, rect.size.width - size.width, rect.size.height - size.height))
        return shape.path(in: CGRect(origin: point, size: size))
    }
    nonisolated var animatableData: AnimatablePair<Content.AnimatableData, CGSize.AnimatableData> {
        get { return .init(shape.animatableData, size.animatableData) }
        set { (shape.animatableData, size.animatableData) = (newValue.first, newValue.second) }
    }
}

@usableFromInline
class AnyShapeBox {
    let path: (CGRect) -> Path
    let size: (ProposedViewSize) -> CGSize
    let data: _AnyAnimatableData
    let updated: (_AnyAnimatableData) -> AnyShapeBox

    init<Content: Shape>(_ shape: Content) {
        path = shape.path(in:)
        size = shape.sizeThatFits(_:)
        data = _AnyAnimatableData(shape.animatableData)
        updated = { data in
            guard let value = data.value as? Content.AnimatableData else { return AnyShapeBox(shape) }
            var copy = shape
            copy.animatableData = value
            return AnyShapeBox(copy)
        }
    }
}

@frozen
public struct AnyShape: Shape, @unchecked Sendable {
    var storage: AnyShapeBox
    public init<Content: Shape>(_ shape: Content) { storage = AnyShapeBox(shape) }
    nonisolated public func path(in rect: CGRect) -> Path { return storage.path(rect) }
    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize { return storage.size(proposal) }
    nonisolated public var animatableData: _AnyAnimatableData {
        get { return storage.data }
        set { storage = storage.updated(newValue) }
    }
}
