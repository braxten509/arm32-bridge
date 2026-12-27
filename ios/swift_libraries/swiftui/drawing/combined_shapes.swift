// Combines two outlines and lets each outline animate independently.
//
// Used by shape intersections, unions and cutouts.
// Uses the filled and open path operations.
//
// Main parts, in order: sizing, outline types, and shape methods.

import CoreGraphics

private func combinedShapeSize(
    _ first: CGSize, _ second: CGSize, _ choose: (CGFloat, CGFloat) -> CGFloat
) -> CGSize {
    return CGSize(width: choose(first.width, second.width), height: choose(first.height, second.height))
}

@frozen
public struct _ShapeIntersection<First: Shape, Second: Shape>: Shape {
    @usableFromInline var lhs: First
    @usableFromInline var rhs: Second
    @usableFromInline var eoFill: Bool

    @usableFromInline nonisolated init(_ lhs: First, _ rhs: Second, eoFill: Bool) {
        self.lhs = lhs
        self.rhs = rhs
        self.eoFill = eoFill
    }

    nonisolated public func path(in rect: CGRect) -> Path {
        return lhs.path(in: rect).intersection(rhs.path(in: rect), eoFill: eoFill)
    }

    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize {
        return combinedShapeSize(lhs.sizeThatFits(proposal), rhs.sizeThatFits(proposal), min)
    }

    public typealias AnimatableData = AnimatablePair<First.AnimatableData, Second.AnimatableData>
    nonisolated public var animatableData: AnimatableData {
        get { return .init(lhs.animatableData, rhs.animatableData) }
        set { (lhs.animatableData, rhs.animatableData) = (newValue.first, newValue.second) }
    }
}

@frozen
public struct _ShapeUnion<First: Shape, Second: Shape>: Shape {
    @usableFromInline var lhs: First
    @usableFromInline var rhs: Second
    @usableFromInline var eoFill: Bool

    @usableFromInline nonisolated init(_ lhs: First, _ rhs: Second, eoFill: Bool) {
        self.lhs = lhs
        self.rhs = rhs
        self.eoFill = eoFill
    }

    nonisolated public func path(in rect: CGRect) -> Path {
        return lhs.path(in: rect).union(rhs.path(in: rect), eoFill: eoFill)
    }

    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize {
        return combinedShapeSize(lhs.sizeThatFits(proposal), rhs.sizeThatFits(proposal), max)
    }

    public typealias AnimatableData = AnimatablePair<First.AnimatableData, Second.AnimatableData>
    nonisolated public var animatableData: AnimatableData {
        get { return .init(lhs.animatableData, rhs.animatableData) }
        set { (lhs.animatableData, rhs.animatableData) = (newValue.first, newValue.second) }
    }
}

@frozen
public struct _ShapeSubtraction<First: Shape, Second: Shape>: Shape {
    @usableFromInline var lhs: First
    @usableFromInline var rhs: Second
    @usableFromInline var eoFill: Bool

    @usableFromInline nonisolated init(_ lhs: First, _ rhs: Second, eoFill: Bool) {
        self.lhs = lhs
        self.rhs = rhs
        self.eoFill = eoFill
    }

    nonisolated public func path(in rect: CGRect) -> Path {
        return lhs.path(in: rect).subtracting(rhs.path(in: rect), eoFill: eoFill)
    }

    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize {
        return lhs.sizeThatFits(proposal)
    }

    public typealias AnimatableData = AnimatablePair<First.AnimatableData, Second.AnimatableData>
    nonisolated public var animatableData: AnimatableData {
        get { return .init(lhs.animatableData, rhs.animatableData) }
        set { (lhs.animatableData, rhs.animatableData) = (newValue.first, newValue.second) }
    }
}

@frozen
public struct _ShapeSymmetricDifference<First: Shape, Second: Shape>: Shape {
    @usableFromInline var lhs: First
    @usableFromInline var rhs: Second
    @usableFromInline var eoFill: Bool

    @usableFromInline nonisolated init(_ lhs: First, _ rhs: Second, eoFill: Bool) {
        self.lhs = lhs
        self.rhs = rhs
        self.eoFill = eoFill
    }

    nonisolated public func path(in rect: CGRect) -> Path {
        return lhs.path(in: rect).symmetricDifference(rhs.path(in: rect), eoFill: eoFill)
    }

    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize {
        return combinedShapeSize(lhs.sizeThatFits(proposal), rhs.sizeThatFits(proposal), max)
    }

    public typealias AnimatableData = AnimatablePair<First.AnimatableData, Second.AnimatableData>
    nonisolated public var animatableData: AnimatableData {
        get { return .init(lhs.animatableData, rhs.animatableData) }
        set { (lhs.animatableData, rhs.animatableData) = (newValue.first, newValue.second) }
    }
}

@frozen
public struct _ShapeLineIntersection<First: Shape, Second: Shape>: Shape {
    @usableFromInline var lhs: First
    @usableFromInline var rhs: Second
    @usableFromInline var eoFill: Bool

    @usableFromInline nonisolated init(_ lhs: First, _ rhs: Second, eoFill: Bool) {
        self.lhs = lhs
        self.rhs = rhs
        self.eoFill = eoFill
    }

    nonisolated public func path(in rect: CGRect) -> Path {
        return lhs.path(in: rect).lineIntersection(rhs.path(in: rect), eoFill: eoFill)
    }

    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize {
        return combinedShapeSize(lhs.sizeThatFits(proposal), rhs.sizeThatFits(proposal), min)
    }

    public typealias AnimatableData = AnimatablePair<First.AnimatableData, Second.AnimatableData>
    nonisolated public var animatableData: AnimatableData {
        get { return .init(lhs.animatableData, rhs.animatableData) }
        set { (lhs.animatableData, rhs.animatableData) = (newValue.first, newValue.second) }
    }
}

@frozen
public struct _ShapeLineSubtraction<First: Shape, Second: Shape>: Shape {
    @usableFromInline var lhs: First
    @usableFromInline var rhs: Second
    @usableFromInline var eoFill: Bool

    @usableFromInline nonisolated init(_ lhs: First, _ rhs: Second, eoFill: Bool) {
        self.lhs = lhs
        self.rhs = rhs
        self.eoFill = eoFill
    }

    nonisolated public func path(in rect: CGRect) -> Path {
        return lhs.path(in: rect).lineSubtraction(rhs.path(in: rect), eoFill: eoFill)
    }

    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize {
        return lhs.sizeThatFits(proposal)
    }

    public typealias AnimatableData = AnimatablePair<First.AnimatableData, Second.AnimatableData>
    nonisolated public var animatableData: AnimatableData {
        get { return .init(lhs.animatableData, rhs.animatableData) }
        set { (lhs.animatableData, rhs.animatableData) = (newValue.first, newValue.second) }
    }
}

extension Shape {
    nonisolated public func intersection<Other: Shape>(_ other: Other, eoFill: Bool = false) -> some Shape {
        return _ShapeIntersection(self, other, eoFill: eoFill)
    }

    nonisolated public func union<Other: Shape>(_ other: Other, eoFill: Bool = false) -> some Shape {
        return _ShapeUnion(self, other, eoFill: eoFill)
    }

    nonisolated public func subtracting<Other: Shape>(_ other: Other, eoFill: Bool = false) -> some Shape {
        return _ShapeSubtraction(self, other, eoFill: eoFill)
    }

    nonisolated public func symmetricDifference<Other: Shape>(_ other: Other, eoFill: Bool = false) -> some Shape {
        return _ShapeSymmetricDifference(self, other, eoFill: eoFill)
    }

    nonisolated public func lineIntersection<Other: Shape>(_ other: Other, eoFill: Bool = false) -> some Shape {
        return _ShapeLineIntersection(self, other, eoFill: eoFill)
    }

    nonisolated public func lineSubtraction<Other: Shape>(_ other: Other, eoFill: Bool = false) -> some Shape {
        return _ShapeLineSubtraction(self, other, eoFill: eoFill)
    }
}
