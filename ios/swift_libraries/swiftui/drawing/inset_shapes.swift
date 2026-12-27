// Preserves the outline types used when a shape draws inside its edge.
//
// Used by inset shapes and inside strokes.
// Uses the base shape's outline and its animated values.
//
// Main parts, in order: inset bounds, fixed outlines, and rounded outlines.

import CoreGraphics

private func insetShapeBounds(_ rect: CGRect, by amount: CGFloat) -> CGRect? {
    let width = rect.size.width - 2 * amount
    let height = rect.size.height - 2 * amount
    guard width >= 0, height >= 0 else { return nil }
    return CGRect(rect.left + amount, rect.top + amount, width, height)
}

extension Rectangle {
    @frozen @usableFromInline
    struct _Inset: InsettableShape, BitwiseCopyable {
        @usableFromInline var amount: CGFloat

        @usableFromInline nonisolated init(amount: CGFloat) {
            self.amount = amount
        }

        @usableFromInline nonisolated var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }

        @usableFromInline nonisolated func path(in rect: CGRect) -> Path {
            guard let bounds = insetShapeBounds(rect, by: amount) else { return Path() }
            return Rectangle().path(in: bounds)
        }

        @usableFromInline nonisolated var animatableData: CGFloat {
            get { return amount }
            set { amount = newValue }
        }

        @usableFromInline nonisolated func inset(by amount: CGFloat) -> Self {
            return Self(amount: self.amount + amount)
        }
    }
}

extension Ellipse {
    @frozen @usableFromInline
    struct _Inset: InsettableShape, BitwiseCopyable {
        @usableFromInline var amount: CGFloat

        @usableFromInline nonisolated init(amount: CGFloat) {
            self.amount = amount
        }

        @usableFromInline nonisolated var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }

        @usableFromInline nonisolated func path(in rect: CGRect) -> Path {
            guard let bounds = insetShapeBounds(rect, by: amount) else { return Path() }
            return Ellipse().path(in: bounds)
        }

        @usableFromInline nonisolated var animatableData: CGFloat {
            get { return amount }
            set { amount = newValue }
        }

        @usableFromInline nonisolated func inset(by amount: CGFloat) -> Self {
            return Self(amount: self.amount + amount)
        }
    }
}

extension Circle {
    @frozen @usableFromInline
    struct _Inset: InsettableShape, BitwiseCopyable {
        @usableFromInline var amount: CGFloat

        @usableFromInline nonisolated init(amount: CGFloat) {
            self.amount = amount
        }

        @usableFromInline nonisolated var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }

        @usableFromInline nonisolated func path(in rect: CGRect) -> Path {
            guard let bounds = insetShapeBounds(rect, by: amount) else { return Path() }
            return Circle().path(in: bounds)
        }

        @usableFromInline nonisolated var animatableData: CGFloat {
            get { return amount }
            set { amount = newValue }
        }

        @usableFromInline nonisolated func inset(by amount: CGFloat) -> Self {
            return Self(amount: self.amount + amount)
        }
    }
}

extension Capsule {
    @frozen @usableFromInline
    struct _Inset: InsettableShape, BitwiseCopyable {
        @usableFromInline var amount: CGFloat

        @usableFromInline nonisolated init(amount: CGFloat) {
            self.amount = amount
        }

        @usableFromInline nonisolated var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }

        @usableFromInline nonisolated func path(in rect: CGRect) -> Path {
            let (inset, style) = Self._extractInset(amount)
            guard let bounds = insetShapeBounds(rect, by: inset) else { return Path() }
            return Capsule(style: style).path(in: bounds)
        }

        @usableFromInline nonisolated var animatableData: CGFloat {
            get { return Self._extractInset(amount).0 }
            set { amount = Self._makeInset(newValue, style: Self._extractInset(amount).1) }
        }

        @usableFromInline nonisolated func inset(by amount: CGFloat) -> Self {
            let (inset, style) = Self._extractInset(self.amount)
            return Self(amount: Self._makeInset(inset + amount, style: style))
        }

        @usableFromInline nonisolated static func _makeInset(_ inset: CGFloat, style: RoundedCornerStyle) -> CGFloat {
            let bits = unsafeBitCast(inset, to: UInt.self)
            let even = bits - bits % 2
            let packed = style == .continuous ? even + 1 : even
            return unsafeBitCast(packed, to: CGFloat.self)
        }

        @usableFromInline nonisolated static func _extractInset(_ inset: CGFloat) -> (CGFloat, RoundedCornerStyle) {
            let bits = unsafeBitCast(inset, to: UInt.self)
            let flag = bits % 2
            return (unsafeBitCast(bits - flag, to: CGFloat.self), flag == 0 ? .circular : .continuous)
        }
    }
}

extension RoundedRectangle {
    @frozen @usableFromInline
    struct _Inset: InsettableShape {
        @usableFromInline var base: RoundedRectangle
        @usableFromInline var amount: CGFloat

        @usableFromInline nonisolated init(base: RoundedRectangle, amount: CGFloat) {
            self.base = base
            self.amount = amount
        }

        @usableFromInline nonisolated var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }

        @usableFromInline nonisolated func path(in rect: CGRect) -> Path {
            let size = CGSize(width: base.cornerSize.width - amount, height: base.cornerSize.height - amount)
            let outline = RoundedRectangle(cornerSize: size, style: base.style)
            guard let bounds = insetShapeBounds(rect, by: amount) else { return Path() }
            return outline.path(in: bounds)
        }

        @usableFromInline nonisolated var animatableData: AnimatablePair<RoundedRectangle.AnimatableData, CGFloat> {
            get { return .init(base.animatableData, amount) }
            set { (base.animatableData, amount) = (newValue.first, newValue.second) }
        }

        @usableFromInline nonisolated func inset(by amount: CGFloat) -> Self {
            return Self(base: base, amount: self.amount + amount)
        }
    }
}

extension UnevenRoundedRectangle {
    @frozen @usableFromInline
    struct _Inset: InsettableShape {
        @usableFromInline var base: UnevenRoundedRectangle
        @usableFromInline var amount: CGFloat

        @usableFromInline nonisolated init(base: UnevenRoundedRectangle, amount: CGFloat) {
            self.base = base
            self.amount = amount
        }

        @usableFromInline nonisolated var layoutDirectionBehavior: LayoutDirectionBehavior { return .mirrors }

        @usableFromInline nonisolated func path(in rect: CGRect) -> Path {
            let corners = base.cornerRadii
            let outline = UnevenRoundedRectangle(
                topLeadingRadius: corners.topLeading - amount, bottomLeadingRadius: corners.bottomLeading - amount,
                bottomTrailingRadius: corners.bottomTrailing - amount, topTrailingRadius: corners.topTrailing - amount,
                style: base.style)
            guard let bounds = insetShapeBounds(rect, by: amount) else { return Path() }
            return outline.path(in: bounds)
        }

        @usableFromInline nonisolated var animatableData: AnimatablePair<UnevenRoundedRectangle.AnimatableData,
        CGFloat> {
            get { return .init(base.animatableData, amount) }
            set { (base.animatableData, amount) = (newValue.first, newValue.second) }
        }

        @usableFromInline nonisolated func inset(by amount: CGFloat) -> Self {
            return Self(base: base, amount: self.amount + amount)
        }
    }
}
