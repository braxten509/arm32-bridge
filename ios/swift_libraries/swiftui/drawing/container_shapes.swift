// Sizes corners from the nearest rounded container.
//
// Used by relative shapes and concentric rectangles.
// Uses the view's place inside its container and rounded paths.
//
// Main parts, in order: corner values, rounded shape descriptions, and relative shapes.

import CoreGraphics
import UIKit

extension Edge.Corner {
    public struct Style: Hashable, Animatable, Sendable, ExpressibleByIntegerLiteral, ExpressibleByFloatLiteral {
        var radius: CGFloat
        var followsContainer: Bool
        public init(integerLiteral value: Int) { self = .fixed(CGFloat(value)) }
        public init(floatLiteral value: Float) { self = .fixed(CGFloat(value)) }
        public static func fixed(_ radius: CGFloat) -> Self { return Self(radius: radius, followsContainer: false) }
        public static var concentric: Self { return concentric(minimum: nil) }
        public static func concentric(minimum: Self? = nil) -> Self {
            return Self(radius: minimum?.radius ?? 0, followsContainer: true)
        }
        private init(radius: CGFloat, followsContainer: Bool) {
            (self.radius, self.followsContainer) = (radius, followsContainer)
        }

        public struct AnimatableData: VectorArithmetic, Sendable {
            var radius: CGFloat
            public static var zero: Self { return Self(radius: 0) }
            public static func + (first: Self, second: Self) -> Self {
                return Self(radius: first.radius + second.radius)
            }
            public static func - (first: Self, second: Self) -> Self {
                return Self(radius: first.radius - second.radius)
            }
            public var magnitudeSquared: Double { return radius.magnitudeSquared }
            public mutating func scale(by factor: Double) { radius.scale(by: factor) }
        }

        public var animatableData: AnimatableData {
            get { return AnimatableData(radius: radius) }
            set { radius = newValue.radius }
        }
    }
}

@frozen
public struct RectangleCornerInsets: Hashable, @unchecked Sendable {
    public var topLeading: CGSize
    public var topTrailing: CGSize
    public var bottomLeading: CGSize
    public var bottomTrailing: CGSize

    public init() { self.init(topLeading: .zero, topTrailing: .zero, bottomLeading: .zero, bottomTrailing: .zero) }
    public init(topLeading: CGSize, topTrailing: CGSize, bottomLeading: CGSize, bottomTrailing: CGSize) {
        (self.topLeading, self.topTrailing) = (topLeading, topTrailing)
        (self.bottomLeading, self.bottomTrailing) = (bottomLeading, bottomTrailing)
    }

    public func hash(into hasher: inout Hasher) {
        for size in [topLeading, topTrailing, bottomLeading, bottomTrailing] {
            hasher.combine(size.width)
            hasher.combine(size.height)
        }
    }
}

public protocol RoundedRectangularShape: InsettableShape {
    typealias Corners = RoundedRectangularShapeCorners
    func corners(in size: CGSize?) -> Corners?
}

public struct RoundedRectangularShapeCorners: Hashable, Animatable, Sendable {
    public var topLeading: Edge.Corner.Style
    public var bottomLeading: Edge.Corner.Style
    public var topTrailing: Edge.Corner.Style
    public var bottomTrailing: Edge.Corner.Style

    public init(
        topLeading: Edge.Corner.Style = 0, topTrailing: Edge.Corner.Style = 0,
        bottomLeading: Edge.Corner.Style = 0, bottomTrailing: Edge.Corner.Style = 0
    ) {
        (self.topLeading, self.topTrailing) = (topLeading, topTrailing)
        (self.bottomLeading, self.bottomTrailing) = (bottomLeading, bottomTrailing)
    }
    public init(all: Edge.Corner.Style) {
        self.init(topLeading: all, topTrailing: all, bottomLeading: all, bottomTrailing: all)
    }
    public static func fixed(_ radius: CGFloat) -> Self { return Self(all: .fixed(radius)) }
    public static var concentric: Self { return Self(all: .concentric) }
    public static func concentric(minimum: Edge.Corner.Style? = nil) -> Self {
        return Self(all: .concentric(minimum: minimum))
    }
    public subscript(corner: Edge.Corner) -> Edge.Corner.Style {
        switch corner {
        case .topLeading: return topLeading
        case .topTrailing: return topTrailing
        case .bottomLeading: return bottomLeading
        case .bottomTrailing: return bottomTrailing
        }
    }

    public struct AnimatableData: VectorArithmetic, @unchecked Sendable {
        var radii: RectangleCornerRadii.AnimatableData
        public static var zero: Self { return Self(radii: .zero) }
        public static func + (first: Self, second: Self) -> Self { return Self(radii: first.radii + second.radii) }
        public static func - (first: Self, second: Self) -> Self { return Self(radii: first.radii - second.radii) }
        public var magnitudeSquared: Double { return radii.magnitudeSquared }
        public mutating func scale(by factor: Double) { radii.scale(by: factor) }
    }
    public var animatableData: AnimatableData {
        get {
            return AnimatableData(
                radii: .init(
                    .init(topLeading.radius, topTrailing.radius),
                    .init(bottomTrailing.radius, bottomLeading.radius)))
        }
        set {
            (topLeading.radius, topTrailing.radius) = (newValue.radii.first.first, newValue.radii.first.second)
            (bottomTrailing.radius, bottomLeading.radius) = (newValue.radii.second.first, newValue.radii.second.second)
        }
    }
}

extension Rectangle: RoundedRectangularShape {
    public func corners(in size: CGSize?) -> Corners? { return .fixed(0) }
}
extension Circle: RoundedRectangularShape {
    public func corners(in size: CGSize?) -> Corners? {
        return size.map { .fixed(min($0.width, $0.height) / 2) }
    }
}
extension Capsule: RoundedRectangularShape {
    public func corners(in size: CGSize?) -> Corners? {
        return size.map { .fixed(min($0.width, $0.height) / 2) }
    }
}
extension RoundedRectangle: RoundedRectangularShape {
    public func corners(in size: CGSize?) -> Corners? { return .fixed(min(cornerSize.width, cornerSize.height)) }
}
extension UnevenRoundedRectangle: RoundedRectangularShape {
    public func corners(in size: CGSize?) -> Corners? {
        return Corners(
            topLeading: .fixed(cornerRadii.topLeading), topTrailing: .fixed(cornerRadii.topTrailing),
            bottomLeading: .fixed(cornerRadii.bottomLeading), bottomTrailing: .fixed(cornerRadii.bottomTrailing))
    }
}

struct ContainerDrawing {
    let spot: Spot
    let path: (CGRect, CGFloat) -> Path
    let corners: (CGSize) -> RoundedRectangularShapeCorners?
}

private struct ContainerDrawingKey: EnvironmentKey { static let defaultValue: ContainerDrawing? = nil }
extension EnvironmentValues {
    var drawingContainer: ContainerDrawing? {
        get { return self[ContainerDrawingKey.self] }
        set { self[ContainerDrawingKey.self] = newValue }
    }
}

private struct ContainerOutline<Bounds: InsettableShape>: ViewModifier {
    let shape: Bounds
    let corners: (CGSize) -> RoundedRectangularShapeCorners?
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let spot = inputs.node.kept["container place"] as? Spot ?? Spot()
        inputs.node.kept["container place"] = spot
        let shape = moved(modifier.value.shape, inputs, "container shape")
        var inside = inputs
        inside.environment.drawingContainer = ContainerDrawing(
            spot: spot, path: { shape.inset(by: $1).path(in: $0) }, corners: modifier.value.corners)
        return body(_Graph(), inside).changing { item in
            item.placed { place, look, host, put in
                spot.note(place.rectangle, look, host)
                put(place, look, host)
            }
        }
    }
}

@frozen
nonisolated public struct _ContainerShapeModifier<Bounds: InsettableShape>: ViewModifier {
    public var shape: Bounds
    public typealias Body = Never

    nonisolated public init(shape: Bounds) { self.shape = shape }

    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let outline = ContainerOutline(shape: modifier.value.shape, corners: { _ in nil })
        return ContainerOutline<Bounds>._makeView(modifier: _GraphValue(outline), inputs: inputs, body: body)
    }
}

@frozen
nonisolated public struct _ContainerRoundedRectangularShapeModifier<Bounds: RoundedRectangularShape>: ViewModifier {
    public var shape: Bounds
    public typealias Body = Never

    nonisolated public init(shape: Bounds) { self.shape = shape }

    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let shape = modifier.value.shape
        let outline = ContainerOutline(shape: shape, corners: { shape.corners(in: $0) })
        return ContainerOutline<Bounds>._makeView(modifier: _GraphValue(outline), inputs: inputs, body: body)
    }
}

extension View {
    @_disfavoredOverload
    nonisolated public func containerShape<Bounds: InsettableShape>(_ shape: Bounds) -> some View {
        return modifier(_ContainerShapeModifier(shape: shape))
    }
    nonisolated public func containerShape(_ shape: some RoundedRectangularShape) -> some View {
        return modifier(_ContainerRoundedRectangularShapeModifier(shape: shape))
    }
}

protocol ContainerDrawingShape {
    func path(in rect: CGRect, container: ContainerDrawing, containerBounds: CGRect) -> Path
}

@frozen
public struct ContainerRelativeShape: InsettableShape, ContainerDrawingShape {
    public init() {}
    nonisolated public func path(in rect: CGRect) -> Path { return Path(rect) }
    nonisolated public func inset(by amount: CGFloat) -> some InsettableShape { return _Inset(amount: amount) }

    func path(in rect: CGRect, container: ContainerDrawing, containerBounds: CGRect) -> Path {
        return _Inset(amount: 0).path(in: rect, container: container, containerBounds: containerBounds)
    }

    @usableFromInline
    @frozen
    struct _Inset: InsettableShape, ContainerDrawingShape {
        @usableFromInline var amount: CGFloat
        @usableFromInline init(amount: CGFloat) { self.amount = amount }

        @usableFromInline nonisolated func path(in rect: CGRect) -> Path {
            return Path(
                CGRect(
                    rect.left + amount, rect.top + amount,
                    max(0, rect.size.width - 2 * amount), max(0, rect.size.height - 2 * amount)))
        }

        func path(in rect: CGRect, container: ContainerDrawing, containerBounds: CGRect) -> Path {
            let inset = min(
                rect.left - containerBounds.left, rect.top - containerBounds.top,
                containerBounds.right - rect.right, containerBounds.bottom - rect.bottom)
            return container.path(containerBounds, max(0, inset) + amount)
        }

        @usableFromInline nonisolated func inset(by amount: CGFloat) -> Self {
            return Self(amount: self.amount + amount)
        }
        @usableFromInline nonisolated var animatableData: CGFloat {
            get { return amount }
            set { amount = newValue }
        }
    }
}

public struct ConcentricRectangle: Shape, ContainerDrawingShape {
    var corners: RoundedRectangularShapeCorners
    var isUniform: Bool
    public init() { self.init(corners: .concentric) }
    public init(corners: Edge.Corner.Style, isUniform: Bool = false) {
        self.corners = RoundedRectangularShapeCorners(all: corners)
        self.isUniform = isUniform
    }
    public init(
        topLeadingCorner: Edge.Corner.Style = .concentric, topTrailingCorner: Edge.Corner.Style = .concentric,
        bottomLeadingCorner: Edge.Corner.Style = .concentric, bottomTrailingCorner: Edge.Corner.Style = .concentric
    ) {
        corners = .init(
            topLeading: topLeadingCorner, topTrailing: topTrailingCorner,
            bottomLeading: bottomLeadingCorner, bottomTrailing: bottomTrailingCorner)
        isUniform = false
    }
    public init(
        uniformTopCorners: Edge.Corner.Style = .concentric, uniformBottomCorners: Edge.Corner.Style = .concentric
    ) {
        self.init(
            topLeadingCorner: uniformTopCorners, topTrailingCorner: uniformTopCorners,
            bottomLeadingCorner: uniformBottomCorners, bottomTrailingCorner: uniformBottomCorners)
    }
    public init(
        uniformLeadingCorners: Edge.Corner.Style = .concentric, uniformTrailingCorners: Edge.Corner.Style = .concentric
    ) {
        self.init(
            topLeadingCorner: uniformLeadingCorners, topTrailingCorner: uniformTrailingCorners,
            bottomLeadingCorner: uniformLeadingCorners, bottomTrailingCorner: uniformTrailingCorners)
    }
    public init(
        uniformTopCorners: Edge.Corner.Style = .concentric, bottomLeadingCorner: Edge.Corner.Style = .concentric,
        bottomTrailingCorner: Edge.Corner.Style = .concentric
    ) {
        self.init(
            topLeadingCorner: uniformTopCorners, topTrailingCorner: uniformTopCorners,
            bottomLeadingCorner: bottomLeadingCorner, bottomTrailingCorner: bottomTrailingCorner)
    }
    public init(
        uniformBottomCorners: Edge.Corner.Style = .concentric, topLeadingCorner: Edge.Corner.Style = .concentric,
        topTrailingCorner: Edge.Corner.Style = .concentric
    ) {
        self.init(
            topLeadingCorner: topLeadingCorner, topTrailingCorner: topTrailingCorner,
            bottomLeadingCorner: uniformBottomCorners, bottomTrailingCorner: uniformBottomCorners)
    }
    public init(
        uniformLeadingCorners: Edge.Corner.Style = .concentric, topTrailingCorner: Edge.Corner.Style = .concentric,
        bottomTrailingCorner: Edge.Corner.Style = .concentric
    ) {
        self.init(
            topLeadingCorner: uniformLeadingCorners, topTrailingCorner: topTrailingCorner,
            bottomLeadingCorner: uniformLeadingCorners, bottomTrailingCorner: bottomTrailingCorner)
    }
    public init(
        uniformTrailingCorners: Edge.Corner.Style = .concentric, topLeadingCorner: Edge.Corner.Style = .concentric,
        bottomLeadingCorner: Edge.Corner.Style = .concentric
    ) {
        self.init(
            topLeadingCorner: topLeadingCorner, topTrailingCorner: uniformTrailingCorners,
            bottomLeadingCorner: bottomLeadingCorner, bottomTrailingCorner: uniformTrailingCorners)
    }

    nonisolated public func path(in rect: CGRect) -> Path { return outline(rect, outer: nil, outerBounds: rect) }
    func path(in rect: CGRect, container: ContainerDrawing, containerBounds: CGRect) -> Path {
        return outline(rect, outer: container.corners(containerBounds.size), outerBounds: containerBounds)
    }

    private func outline(_ rect: CGRect, outer: RoundedRectangularShapeCorners?, outerBounds: CGRect) -> Path {
        let left = rect.left - outerBounds.left
        let top = rect.top - outerBounds.top
        let right = outerBounds.right - rect.right
        let bottom = outerBounds.bottom - rect.bottom
        let insets = [min(left, top), min(right, top), min(left, bottom), min(right, bottom)]
        let values = zip(Edge.Corner.allCases, insets).map { corner, inset in
            let style = corners[corner]
            if style.followsContainer, let outer { return max(style.radius, outer[corner].radius - inset) }
            return style.radius
        }
        let uniform = values.min() ?? 0
        return Path(
            roundedRect: rect,
            cornerRadii: RectangleCornerRadii(
                topLeading: isUniform ? uniform : values[0], bottomLeading: isUniform ? uniform : values[2],
                bottomTrailing: isUniform ? uniform : values[3], topTrailing: isUniform ? uniform : values[1]))
    }

    public struct AnimatableData: VectorArithmetic, @unchecked Sendable {
        var corners: RoundedRectangularShapeCorners.AnimatableData
        public static var zero: Self { return Self(corners: .zero) }
        public static func + (first: Self, second: Self) -> Self {
            return Self(corners: first.corners + second.corners)
        }
        public static func - (first: Self, second: Self) -> Self {
            return Self(corners: first.corners - second.corners)
        }
        public var magnitudeSquared: Double { return corners.magnitudeSquared }
        public mutating func scale(by factor: Double) { corners.scale(by: factor) }
    }

    nonisolated public var animatableData: AnimatableData {
        get { return AnimatableData(corners: corners.animatableData) }
        set { corners.animatableData = newValue.corners }
    }
}
