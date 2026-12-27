// Lets CoreGraphics points, sizes, rectangles, vectors and transforms serve as dictionary keys.
//
// Used by games that group positions or directions.
// Uses the stored numbers and Swift's Hasher.
//
// Main parts, in order: points, sizes, rectangles, vectors, transforms, and the added rectangle members.

@_exported import CoreGraphics

extension CGPoint: @retroactive Hashable {
    @_alwaysEmitIntoClient public func hash(into hasher: inout Hasher) {
        hasher.combine(x)
        hasher.combine(y)
    }

    @_alwaysEmitIntoClient public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

extension CGSize: @retroactive Hashable {
    @_alwaysEmitIntoClient public func hash(into hasher: inout Hasher) {
        hasher.combine(width)
        hasher.combine(height)
    }

    @_alwaysEmitIntoClient public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

extension CGRect: @retroactive Hashable {
    @_alwaysEmitIntoClient public func hash(into hasher: inout Hasher) {
        // Rectangles with negative sizes are equal to their tidied form, so hash that form.
        let tidied = CGRectStandardize(self)
        hasher.combine(tidied.origin.x)
        hasher.combine(tidied.origin.y)
        hasher.combine(tidied.size.width)
        hasher.combine(tidied.size.height)
    }

    @_alwaysEmitIntoClient public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

extension CGVector: @retroactive Hashable {
    @_alwaysEmitIntoClient public func hash(into hasher: inout Hasher) {
        hasher.combine(dx)
        hasher.combine(dy)
    }

    @_alwaysEmitIntoClient public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

extension CGAffineTransform: @retroactive Hashable {
    @_alwaysEmitIntoClient public func hash(into hasher: inout Hasher) {
        hasher.combine(a)
        hasher.combine(b)
        hasher.combine(c)
        hasher.combine(d)
        hasher.combine(tx)
        hasher.combine(ty)
    }

    @_alwaysEmitIntoClient public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

extension CGRect {
    public var x: CGFloat { origin.x }
    public var y: CGFloat { origin.y }

    @_transparent public func __divided(
        slice: UnsafeMutablePointer<CGRect>, remainder: UnsafeMutablePointer<CGRect>,
        atDistance: CGFloat, from: CGRectEdge
    ) {
        __CGRectDivide(self, slice, remainder, atDistance, from)
    }
}

extension CGAffineTransformComponents {
    @_alwaysEmitIntoClient public init(
        scale: CGSize = .init(width: 1, height: 1), horizontalShear: CGFloat = 0, rotation: CGFloat = 0,
        translation: CGVector = .zero
    ) {
        self.init()
        self.scale = scale
        self.horizontalShear = horizontalShear
        self.rotation = rotation
        self.translation = translation
    }
}
