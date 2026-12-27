// Supplies arithmetic used by layout and animations.
//
// Used by programs that work with layout values.
// Uses the standard library's ordering and rounding operations.
//
// Main parts, in order: bounds, rounding, and option sets.

extension Comparable {
    public func clamp(min minimum: Self, max maximum: Self) -> Self {
        return Swift.min(Swift.max(self, minimum), maximum)
    }

    public mutating func clamp(to limits: ClosedRange<Self>) { self = clamped(to: limits) }

    public func clamped(to limits: ClosedRange<Self>) -> Self {
        return clamp(min: limits.lowerBound, max: limits.upperBound)
    }
}

extension FloatingPoint {
    public func approximates(_ value: Self, epsilon: Self) -> Bool {
        return self == value || (self - value).magnitude <= epsilon
    }

    public mutating func round(_ rule: FloatingPointRoundingRule, toMultipleOf multiple: Self) {
        self = rounded(rule, toMultipleOf: multiple)
    }

    public mutating func round(toMultipleOf multiple: Self) { self = rounded(toMultipleOf: multiple) }

    public mutating func roundToNearestOrUp(toMultipleOf multiple: Self) {
        self = roundedToNearestOrUp(toMultipleOf: multiple)
    }

    public func rounded(_ rule: FloatingPointRoundingRule, toMultipleOf multiple: Self) -> Self {
        guard multiple.isFinite, !multiple.isZero, isFinite else { return self }
        let step = multiple.magnitude
        return (self / step).rounded(rule) * step
    }

    public func rounded(toMultipleOf multiple: Self) -> Self {
        return rounded(.toNearestOrAwayFromZero, toMultipleOf: multiple)
    }

    public func roundedToNearestOrUp(toMultipleOf multiple: Self) -> Self {
        guard multiple.isFinite, !multiple.isZero, isFinite else { return self }
        let step = multiple.magnitude
        let units = self / step
        let lower = units.rounded(.down)
        return ((units - lower) * 2 < 1 ? lower : lower + 1) * step
    }
}

extension OptionSet {
    public mutating func setValue(_ value: Bool, for set: Self) {
        if value { formUnion(set) } else { subtract(set) }
    }
}

extension Collection {
    public var nilIfEmpty: Self? { return isEmpty ? nil : self }
}
