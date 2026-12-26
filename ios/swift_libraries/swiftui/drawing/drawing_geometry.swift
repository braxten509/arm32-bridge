// Adds the point, size and rectangle operations that drawing clients use.
//
// Used by programs that calculate layout or draw outlines.
// Uses the same axes and rectangle math as the view layout.
//
// Main parts, in order: points, sizes, and rectangles.

import CoreGraphics

private func onMultiple(_ value: CGFloat, _ step: CGFloat, _ rule: FloatingPointRoundingRule) -> CGFloat {
    guard step.isFinite, step != 0 else { return value }
    return (value / abs(step)).rounded(rule) * abs(step)
}

private func onMultipleTiesUp(_ value: CGFloat, _ step: CGFloat) -> CGFloat {
    guard step.isFinite, step != 0 else { return value }
    return ((value / abs(step)) + 0.5).rounded(.down) * abs(step)
}

extension CGPoint {
    public init(_ size: CGSize) { self.init(x: size.width, y: size.height) }
    public init(_ firstValue: CGFloat, in first: Axis, by otherValue: CGFloat) {
        self.init(x: first == .horizontal ? firstValue : otherValue, y: first == .vertical ? firstValue : otherValue)
    }

    public static var infinity: CGPoint { return CGPoint(x: CGFloat.infinity, y: CGFloat.infinity) }
    public var isFinite: Bool { return x.isFinite && y.isFinite }
    public var isNaN: Bool { return x.isNaN || y.isNaN }
    public var isNegative: Bool { return x < 0 || y < 0 }
    public var flushingNaNs: CGPoint { return CGPoint(x: x.isNaN ? 0 : x, y: y.isNaN ? 0 : y) }
    public var flushingNegatives: CGPoint { return CGPoint(x: max(0, x), y: max(0, y)) }
    public func approximates(_ other: CGPoint, epsilon: CGFloat) -> Bool {
        return abs(x - other.x) <= epsilon && abs(y - other.y) <= epsilon
    }

    public func applying(_ transform: ProjectionTransform) -> CGPoint { return transform.moved(self) }
    public func offset(by offset: CGSize) -> CGPoint { return offsetBy(dx: offset.width, dy: offset.height) }
    public func offsetBy(dx: CGFloat, dy: CGFloat) -> CGPoint { return CGPoint(x: x + dx, y: y + dy) }
    public func offsetBy(dx: CGFloat) -> CGPoint { return offsetBy(dx: dx, dy: 0) }
    public func offsetBy(dy: CGFloat) -> CGPoint { return offsetBy(dx: 0, dy: dy) }
    public func scaled(by scale: CGFloat) -> CGPoint { return scaledBy(x: scale, y: scale) }
    public func scaledBy(x: CGFloat, y: CGFloat) -> CGPoint { return CGPoint(x: self.x * x, y: self.y * y) }
    public func scaledBy(x: CGFloat) -> CGPoint { return scaledBy(x: x, y: 1) }
    public func scaledBy(y: CGFloat) -> CGPoint { return scaledBy(x: 1, y: y) }

    public func clamped(rect: CGRect) -> CGPoint {
        return CGPoint(x: min(max(x, rect.left), rect.right), y: min(max(y, rect.top), rect.bottom))
    }
    public func clamped(size: CGSize) -> CGPoint { return clamped(rect: CGRect(origin: .zero, size: size)) }
    public mutating func clamp(rect: CGRect) { self = clamped(rect: rect) }
    public mutating func clamp(size: CGSize) { self = clamped(size: size) }

    public func rounded(_ rule: FloatingPointRoundingRule, toMultipleOf step: CGFloat) -> CGPoint {
        return CGPoint(x: onMultiple(x, step, rule), y: onMultiple(y, step, rule))
    }
    public func rounded(toMultipleOf step: CGFloat) -> CGPoint {
        return rounded(.toNearestOrAwayFromZero, toMultipleOf: step)
    }
    public mutating func round(_ rule: FloatingPointRoundingRule, toMultipleOf step: CGFloat) {
        self = rounded(rule, toMultipleOf: step)
    }
    public mutating func round(toMultipleOf step: CGFloat) { self = rounded(toMultipleOf: step) }
    public func roundedToNearestOrUp(toMultipleOf step: CGFloat) -> CGPoint {
        return CGPoint(x: onMultipleTiesUp(x, step), y: onMultipleTiesUp(y, step))
    }
    public mutating func roundToNearestOrUp(toMultipleOf step: CGFloat) {
        self = roundedToNearestOrUp(toMultipleOf: step)
    }

    public static func + (point: CGPoint, size: CGSize) -> CGPoint { return point.offset(by: size) }
    public static func += (point: inout CGPoint, size: CGSize) { point = point + size }
    public static func - (point: CGPoint, size: CGSize) -> CGPoint {
        return point.offsetBy(dx: -size.width, dy: -size.height)
    }
    public static func -= (point: inout CGPoint, size: CGSize) { point = point - size }
    public static func - (first: CGPoint, second: CGPoint) -> CGSize {
        return CGSize(width: first.x - second.x, height: first.y - second.y)
    }
    public static prefix func - (point: CGPoint) -> CGPoint { return point.scaled(by: -1) }
    public static func * (point: CGPoint, factor: CGFloat) -> CGPoint { return point.scaled(by: factor) }
    public static func *= (point: inout CGPoint, factor: CGFloat) { point = point * factor }
}

extension CGSize {
    public init(_ point: CGPoint) { self.init(width: point.x, height: point.y) }
    public init(_ firstValue: CGFloat, in first: Axis, by otherValue: CGFloat) {
        self.init(CGPoint(firstValue, in: first, by: otherValue))
    }

    public var isFinite: Bool { return width.isFinite && height.isFinite }
    public var isNaN: Bool { return width.isNaN || height.isNaN }
    public var isNegative: Bool { return width < 0 || height < 0 }
    public var hasZero: Bool { return width == 0 || height == 0 }
    public var isNonEmpty: Bool { return width > 0 && height > 0 }
    public var flushingNaNs: CGSize { return CGSize(CGPoint(self).flushingNaNs) }
    public var flushingNegatives: CGSize { return CGSize(CGPoint(self).flushingNegatives) }
    public func approximates(_ other: CGSize, epsilon: CGFloat) -> Bool {
        return CGPoint(self).approximates(CGPoint(other), epsilon: epsilon)
    }
    public func contains(point: CGPoint) -> Bool {
        return point.x >= 0 && point.y >= 0 && point.x <= width && point.y <= height
    }
    public func increasedBy(dWidth: CGFloat = 0, dHeight: CGFloat = 0) -> CGSize {
        return CGSize(width: width + dWidth, height: height + dHeight)
    }
    public func scaled(by scale: CGFloat) -> CGSize { return scaledBy(x: scale, y: scale) }
    public func scaled(by scale: CGSize) -> CGSize { return scaledBy(x: scale.width, y: scale.height) }
    public func scaledBy(x: CGFloat = 1, y: CGFloat = 1) -> CGSize {
        return CGSize(width: width * x, height: height * y)
    }
    public func rounded(_ rule: FloatingPointRoundingRule, toMultipleOf step: CGFloat) -> CGSize {
        return CGSize(CGPoint(self).rounded(rule, toMultipleOf: step))
    }
    public func rounded(toMultipleOf step: CGFloat) -> CGSize {
        return rounded(.toNearestOrAwayFromZero, toMultipleOf: step)
    }
    public mutating func round(_ rule: FloatingPointRoundingRule, toMultipleOf step: CGFloat) {
        self = rounded(rule, toMultipleOf: step)
    }
    public mutating func round(toMultipleOf step: CGFloat) { self = rounded(toMultipleOf: step) }
    public static func + (size: CGSize, point: CGPoint) -> CGPoint { return point + size }
    public static func + (first: CGSize, second: CGSize) -> CGSize {
        return first.increasedBy(dWidth: second.width, dHeight: second.height)
    }
    public static func += (first: inout CGSize, second: CGSize) { first = first + second }
    public static prefix func - (size: CGSize) -> CGSize { return size.scaled(by: -1) }
    public static func - (first: CGSize, second: CGSize) -> CGSize { return first + (-second) }
    public static func -= (first: inout CGSize, second: CGSize) { first = first - second }
    public static func * (size: CGSize, factor: Double) -> CGSize { return size.scaled(by: CGFloat(factor)) }
    public static func *= (size: inout CGSize, factor: Double) { size = size * factor }
    public static func / (size: CGSize, factor: Double) -> CGSize {
        return CGSize(width: size.width / CGFloat(factor), height: size.height / CGFloat(factor))
    }
    public static func /= (size: inout CGSize, factor: Double) { size = size / factor }
}

extension CGRect {
    public init(size: CGSize) { self.init(origin: .zero, size: size) }
    public init(center: CGPoint, size: CGSize) { self.init(position: center, size: size, anchor: .center) }
    public init(position: CGPoint, size: CGSize, anchor: UnitPoint) {
        self.init(position.x - size.width * anchor.x, position.y - size.height * anchor.y, size.width, size.height)
    }
    public var x: CGFloat {
        get { return origin.x }
        set { origin.x = newValue }
    }
    public var y: CGFloat {
        get { return origin.y }
        set { origin.y = newValue }
    }
    public var center: CGPoint {
        get { return middle }
        set { self = CGRect(center: newValue, size: size) }
    }
    public var minXY: CGPoint { return CGPoint(x: min(left, right), y: min(top, bottom)) }
    public var maxXY: CGPoint { return CGPoint(x: max(left, right), y: max(top, bottom)) }
    public var isFinite: Bool { return origin.isFinite && size.isFinite }
    public var flushingNaNs: CGRect { return CGRect(origin: origin.flushingNaNs, size: size.flushingNaNs) }
    public func flushNullToZero() -> CGRect { return origin.x == .infinity || origin.y == .infinity ? .zero : self }
    public func hasIntersection(_ rect: CGRect) -> Bool {
        return min(maxXY.x, rect.maxXY.x) > max(minXY.x, rect.minXY.x)
            && min(maxXY.y, rect.maxXY.y) > max(minXY.y, rect.minXY.y)
    }
    public subscript(axis: Axis) -> ClosedRange<CGFloat> { return minXY[axis]...maxXY[axis] }
    public subscript(edge: Edge) -> CGFloat {
        switch edge {
        case .top: return minXY.y
        case .leading: return minXY.x
        case .bottom: return maxXY.y
        case .trailing: return maxXY.x
        }
    }
    public func offset(by offset: CGSize) -> CGRect { return moved(offset.width, offset.height) }
    public func scaled(by scale: CGFloat) -> CGRect { return scaledBy(x: scale, y: scale) }
    public func scaledBy(x: CGFloat = 1, y: CGFloat = 1) -> CGRect {
        return CGRect(origin: origin.scaledBy(x: x, y: y), size: size.scaledBy(x: x, y: y))
    }
    public mutating func finalizeLayoutDirection(_ layoutDirection: LayoutDirection, parentSize: CGSize) {
        if layoutDirection == .rightToLeft { origin.x = parentSize.width - right }
    }
    public func roundedCoordinatesToNearestOrUp(toMultipleOf step: CGFloat) -> CGRect {
        let first = origin.roundedToNearestOrUp(toMultipleOf: step)
        let last = CGPoint(x: right, y: bottom).roundedToNearestOrUp(toMultipleOf: step)
        return CGRect(origin: first, size: last - first)
    }
    public mutating func roundCoordinatesToNearestOrUp(toMultipleOf step: CGFloat) {
        self = roundedCoordinatesToNearestOrUp(toMultipleOf: step)
    }
}
