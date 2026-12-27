// Effects that move, turn, stretch or skew a finished view without changing the room it takes.
//
// Used by programs' views and by transitions. Uses `Look`'s transform, which a layer of UIKit's does.
//
// Main parts, in order: `ProjectionTransform`, `GeometryEffect`, and the usual effects.

import CoreGraphics
import QuartzCore
import UIKit

@frozen
public struct ProjectionTransform {
    public var m11: CGFloat = 1.0, m12: CGFloat = 0.0, m13: CGFloat = 0.0
    public var m21: CGFloat = 0.0, m22: CGFloat = 1.0, m23: CGFloat = 0.0
    public var m31: CGFloat = 0.0, m32: CGFloat = 0.0, m33: CGFloat = 1.0

    @inlinable
    public init() {}

    @inlinable
    public init(_ flat: CGAffineTransform) {
        (m11, m12, m21) = (flat.a, flat.b, flat.c)
        (m22, m31, m32) = (flat.d, flat.tx, flat.ty)
    }

    /// The same as seen from the front: depth itself is dropped.
    @inlinable
    public init(_ deep: CATransform3D) {
        (m11, m12, m13) = (deep.m11, deep.m12, deep.m14)
        (m21, m22, m23) = (deep.m21, deep.m22, deep.m24)
        (m31, m32, m33) = (deep.m41, deep.m42, deep.m44)
    }

    @inlinable
    public var isIdentity: Bool { return self == ProjectionTransform() }
    @inlinable
    public var isAffine: Bool { return m13 == 0 && m23 == 0 && m33 == 1 }

    /// Turns into the way back; false and unchanged if there is none.
    @discardableResult
    public mutating func invert() -> Bool {
        let (minor1, minor2) = (m22 * m33 - m23 * m32, m23 * m31 - m21 * m33)
        let minor3 = m21 * m32 - m22 * m31
        let whole = m11 * minor1 + m12 * minor2 + m13 * minor3
        guard whole != 0 else { return false }
        var back = ProjectionTransform()
        (back.m11, back.m21, back.m31) = (minor1 / whole, minor2 / whole, minor3 / whole)
        back.m12 = (m13 * m32 - m12 * m33) / whole
        back.m22 = (m11 * m33 - m13 * m31) / whole
        back.m32 = (m12 * m31 - m11 * m32) / whole
        back.m13 = (m12 * m23 - m13 * m22) / whole
        back.m23 = (m13 * m21 - m11 * m23) / whole
        back.m33 = (m11 * m22 - m12 * m21) / whole
        self = back
        return true
    }

    public func inverted() -> ProjectionTransform {
        var back = self
        back.invert()
        return back
    }

    @usableFromInline
    package func dot(
        _ first: (CGFloat, CGFloat, CGFloat), _ second: (CGFloat, CGFloat, CGFloat)
    ) -> CGFloat {
        return first.0 * second.0 + first.1 * second.1 + first.2 * second.2
    }

    @inlinable
    public func concatenating(_ next: ProjectionTransform) -> ProjectionTransform {
        var both = ProjectionTransform()
        both.m11 = m11 * next.m11 + m12 * next.m21 + m13 * next.m31
        both.m12 = m11 * next.m12 + m12 * next.m22 + m13 * next.m32
        both.m13 = m11 * next.m13 + m12 * next.m23 + m13 * next.m33
        both.m21 = m21 * next.m11 + m22 * next.m21 + m23 * next.m31
        both.m22 = m21 * next.m12 + m22 * next.m22 + m23 * next.m32
        both.m23 = m21 * next.m13 + m22 * next.m23 + m23 * next.m33
        both.m31 = m31 * next.m11 + m32 * next.m21 + m33 * next.m31
        both.m32 = m31 * next.m12 + m32 * next.m22 + m33 * next.m32
        both.m33 = m31 * next.m13 + m32 * next.m23 + m33 * next.m33
        return both
    }

    func moved(_ point: CGPoint) -> CGPoint {
        let depth = m13 * point.x + m23 * point.y + m33
        let scale = depth == 0 ? 1 : 1 / depth
        return CGPoint(
            x: (m11 * point.x + m21 * point.y + m31) * scale, y: (m12 * point.x + m22 * point.y + m32) * scale)
    }

    /// The same as seen in a mirror that stands in the middle of `width`.
    func mirrored(_ width: CGFloat) -> ProjectionTransform {
        let mirror = ProjectionTransform(CGAffineTransform(a: -1, b: 0, c: 0, d: 1, tx: width, ty: 0))
        return mirror.concatenating(self).concatenating(mirror)
    }

    /// The same for a layer.
    var layered: CATransform3D {
        var deep = CATransform3DIdentity
        (deep.m11, deep.m12, deep.m14) = (m11, m12, m13)
        (deep.m21, deep.m22, deep.m24) = (m21, m22, m23)
        (deep.m41, deep.m42, deep.m44) = (m31, m32, m33)
        return deep
    }
}

extension ProjectionTransform: Equatable {}

nonisolated public protocol GeometryEffect: Animatable, ViewModifier where Body == Never {
    nonisolated func effectValue(size: CGSize) -> ProjectionTransform
    static var _affectsLayout: Bool { get }
}

extension GeometryEffect {
    public static var _affectsLayout: Bool { return true }

    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let effect = moved(modifier.value, inputs, "effect")
        return body(_Graph(), inputs).changing { item in item.transformed { effect.effectValue(size: $0) } }
    }

    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(
            made: _makeView(modifier: modifier, inputs: inputs.inputs) { body($0, _ViewListInputs(inputs: $1)).made })
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? { return nil }

    @inlinable
    nonisolated public func ignoredByLayout() -> _IgnoredByLayoutEffect<Self> { return _IgnoredByLayoutEffect(self) }
}

extension Item {
    /// The same part, transformed as `transform` tells for its size.
    func transformed(_ transform: @escaping (CGSize) -> ProjectionTransform) -> Item {
        return looking { look, rectangle in
            var own = transform(rectangle.size)
            guard own != ProjectionTransform() else { return }
            let (left, top) = (look.real(rectangle).left, rectangle.top)
            let there = CATransform3DMakeTranslation(-left, -top, 0)
            let back = CATransform3DMakeTranslation(left, top, 0)
            if look.isMirrored { own = own.mirrored(rectangle.size.width) }
            let whole = CATransform3DConcat(CATransform3DConcat(there, own.layered), back)
            look.transform = CATransform3DConcat(whole, look.transform)
        }
    }
}

@frozen
public struct _IgnoredByLayoutEffect<Base: GeometryEffect>: GeometryEffect {
    public var base: Base
    public typealias Body = Never
    public static var _affectsLayout: Bool { return false }
    @inlinable
    public init(_ base: Base) { self.base = base }
    nonisolated public func effectValue(size: CGSize) -> ProjectionTransform { return base.effectValue(size: size) }
    nonisolated public var animatableData: Base.AnimatableData {
        get { return base.animatableData }
        set { base.animatableData = newValue }
    }
}

extension _IgnoredByLayoutEffect: Equatable where Base: Equatable {}

// MARK: The usual effects

/// `work` done around a point of a view, given in parts of its size.
private func around(_ anchor: UnitPoint, _ size: CGSize, _ work: CGAffineTransform) -> ProjectionTransform {
    let (left, top) = (anchor.x * size.width, anchor.y * size.height)
    let there = CGAffineTransform(moving: -left, -top)
    return ProjectionTransform(there.then(work).then(CGAffineTransform(moving: left, top)))
}

@frozen
public struct _OffsetEffect: GeometryEffect, Equatable {
    public var offset: CGSize
    public typealias Body = Never
    @inlinable
    nonisolated public init(offset: CGSize) { self.offset = offset }
    nonisolated public func effectValue(size: CGSize) -> ProjectionTransform {
        return ProjectionTransform(CGAffineTransform(moving: offset.width, offset.height))
    }
    nonisolated public var animatableData: CGSize.AnimatableData {
        get { return offset.animatableData }
        set { offset.animatableData = newValue }
    }
    nonisolated public static func _makeView(
        modifier: _GraphValue<_OffsetEffect>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let offset = moved(modifier.value, inputs, "effect").offset
        // Places keep to whole pixels; what is left of the way is drawn as a transform.
        let scale = UIScreen.main.scale
        let step = CGSize(
            width: (offset.width * scale).rounded() / scale, height: (offset.height * scale).rounded() / scale)
        let rest = _OffsetEffect(offset: CGSize(width: offset.width - step.width, height: offset.height - step.height))
        return body(_Graph(), inputs).changing { item in
            let shifted = rest.offset == .zero ? item : item.transformed { rest.effectValue(size: $0) }
            return shifted.placed { whole, look, host, place in
                place(whole.moved(step.width, step.height), look, host)
            }
        }
    }
}

@frozen
public struct _ScaleEffect: GeometryEffect, Equatable {
    public var scale: CGSize
    public var anchor: UnitPoint
    public typealias Body = Never
    public typealias AnimatableData = AnimatablePair<CGSize.AnimatableData, UnitPoint.AnimatableData>
    @inlinable
    nonisolated public init(scale: CGSize, anchor: UnitPoint = .center) {
        self.scale = scale
        self.anchor = anchor
    }
    nonisolated public func effectValue(size: CGSize) -> ProjectionTransform {
        return around(anchor, size, CGAffineTransform(stretching: scale.width, scale.height))
    }
    nonisolated public var animatableData: AnimatableData {
        get { return AnimatablePair(scale.animatableData, anchor.animatableData) }
        set { (scale.animatableData, anchor.animatableData) = (newValue.first, newValue.second) }
    }
}

@frozen
public struct _RotationEffect: GeometryEffect, Equatable {
    public var angle: Angle
    public var anchor: UnitPoint
    public typealias Body = Never
    public typealias AnimatableData = AnimatablePair<Angle.AnimatableData, UnitPoint.AnimatableData>
    @inlinable
    nonisolated public init(angle: Angle, anchor: UnitPoint = .center) {
        self.angle = angle
        self.anchor = anchor
    }
    nonisolated public func effectValue(size: CGSize) -> ProjectionTransform {
        return around(anchor, size, CGAffineTransform(turning: angle.radians))
    }
    nonisolated public var animatableData: AnimatableData {
        get { return AnimatablePair(angle.animatableData, anchor.animatableData) }
        set { (angle.animatableData, anchor.animatableData) = (newValue.first, newValue.second) }
    }
}

@frozen
public struct _Rotation3DEffect: GeometryEffect, Equatable {
    public var angle: Angle
    public var axis: (x: CGFloat, y: CGFloat, z: CGFloat)
    public var anchor: UnitPoint
    public var anchorZ: CGFloat
    public var perspective: CGFloat
    public typealias Body = Never
    public typealias AnimatableData = AnimatablePair<
        Angle.AnimatableData,
        AnimatablePair<
            CGFloat,
            AnimatablePair<
                CGFloat,
                AnimatablePair<CGFloat, AnimatablePair<UnitPoint.AnimatableData, AnimatablePair<CGFloat, CGFloat>>>
            >
        >
    >

    @export(implementation)
    nonisolated public init(
        angle: Angle, axis: (x: CGFloat, y: CGFloat, z: CGFloat), anchor: UnitPoint = .center, anchorZ: CGFloat = 0,
        perspective: CGFloat = 1
    ) {
        self.angle = angle
        self.axis = axis
        self.anchor = anchor
        self.anchorZ = anchorZ
        self.perspective = perspective
    }

    nonisolated public func effectValue(size: CGSize) -> ProjectionTransform {
        let (left, top) = (anchor.x * size.width, anchor.y * size.height)
        let there = CATransform3DMakeTranslation(-left, -top, -anchorZ)
        let turn = CATransform3DMakeRotation(CGFloat(angle.radians), axis.x, axis.y, axis.z)
        var depth = CATransform3DIdentity
        let length = max(size.width, size.height)
        depth.m34 = length > 0 ? -perspective / length : 0
        let back = CATransform3DMakeTranslation(left, top, anchorZ)
        let turned = CATransform3DConcat(CATransform3DConcat(there, turn), depth)
        return ProjectionTransform(CATransform3DConcat(turned, back))
    }

    nonisolated public var animatableData: AnimatableData {
        get {
            let depths = AnimatablePair(anchorZ, perspective)
            let rest = AnimatablePair(axis.z, AnimatablePair(anchor.animatableData, depths))
            return AnimatablePair(angle.animatableData, AnimatablePair(axis.x, AnimatablePair(axis.y, rest)))
        }
        set {
            angle.animatableData = newValue.first
            let (axes, rest) = (newValue.second, newValue.second.second.second)
            axis = (axes.first, axes.second.first, rest.first)
            anchor.animatableData = rest.second.first
            (anchorZ, perspective) = (rest.second.second.first, rest.second.second.second)
        }
    }

    public static func == (first: _Rotation3DEffect, second: _Rotation3DEffect) -> Bool {
        return first.animatableData == second.animatableData
    }
}

@frozen
public struct _TransformEffect: GeometryEffect, Equatable {
    public var transform: CGAffineTransform
    public typealias Body = Never
    @inlinable
    nonisolated public init(transform: CGAffineTransform) { self.transform = transform }
    nonisolated public func effectValue(size: CGSize) -> ProjectionTransform { return ProjectionTransform(transform) }
}

@frozen
public struct _ProjectionEffect: GeometryEffect, Equatable {
    public var transform: ProjectionTransform
    public typealias Body = Never
    @inlinable
    nonisolated public init(transform: ProjectionTransform) { self.transform = transform }
    nonisolated public func effectValue(size: CGSize) -> ProjectionTransform { return transform }
}

extension View {
    @inlinable
    nonisolated public func offset(_ offset: CGSize) -> some View { return modifier(_OffsetEffect(offset: offset)) }
    @inlinable
    nonisolated public func offset(x: CGFloat = 0, y: CGFloat = 0) -> some View {
        return offset(CGSize(width: x, height: y))
    }
    @inlinable
    nonisolated public func scaleEffect(_ scale: CGSize, anchor: UnitPoint = .center) -> some View {
        return modifier(_ScaleEffect(scale: scale, anchor: anchor))
    }
    @inlinable
    nonisolated public func scaleEffect(_ size: CGFloat, anchor: UnitPoint = .center) -> some View {
        return scaleEffect(CGSize(width: size, height: size), anchor: anchor)
    }
    @inlinable
    nonisolated public func scaleEffect(x: CGFloat = 1.0, y: CGFloat = 1.0, anchor: UnitPoint = .center) -> some View {
        return scaleEffect(CGSize(width: x, height: y), anchor: anchor)
    }
    @inlinable
    nonisolated public func rotationEffect(_ angle: Angle, anchor: UnitPoint = .center) -> some View {
        return modifier(_RotationEffect(angle: angle, anchor: anchor))
    }
    @inlinable
    nonisolated public func rotation3DEffect(
        _ angle: Angle, axis: (x: CGFloat, y: CGFloat, z: CGFloat), anchor: UnitPoint = .center, anchorZ: CGFloat = 0,
        perspective: CGFloat = 1
    ) -> some View {
        return modifier(
            _Rotation3DEffect(angle: angle, axis: axis, anchor: anchor, anchorZ: anchorZ, perspective: perspective))
    }
    @inlinable
    nonisolated public func projectionEffect(_ transform: ProjectionTransform) -> some View {
        return modifier(_ProjectionEffect(transform: transform))
    }
    @inlinable
    nonisolated public func transformEffect(_ transform: CGAffineTransform) -> some View {
        return modifier(_TransformEffect(transform: transform))
    }
}
