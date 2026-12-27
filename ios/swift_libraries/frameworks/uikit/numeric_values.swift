// Lets layout and font values use the arithmetic of their raw numbers.
//
// Used by window levels, font settings, and layout priorities.
// Uses the numbers supplied by the underlying UIKit declarations.
//
// Main parts, in order: arithmetic, UIKit conformances, and content size order.

import Foundation

public protocol _UIKitNumericRawRepresentable: Comparable, RawRepresentable
where RawValue: Comparable, RawValue: Numeric {}

extension _UIKitNumericRawRepresentable {
    public static func < (lhs: Self, rhs: Self) -> Bool { lhs.rawValue < rhs.rawValue }
    public static func + (lhs: Self, rhs: RawValue) -> Self { Self(rawValue: lhs.rawValue + rhs)! }
    public static func + (lhs: RawValue, rhs: Self) -> Self { rhs + lhs }
    public static func - (lhs: Self, rhs: RawValue) -> Self { Self(rawValue: lhs.rawValue - rhs)! }
    public static func - (lhs: Self, rhs: Self) -> RawValue { lhs.rawValue - rhs.rawValue }
    public static func += (lhs: inout Self, rhs: RawValue) { lhs = lhs + rhs }
    public static func -= (lhs: inout Self, rhs: RawValue) { lhs = lhs - rhs }
}

extension UIFont.Weight: _UIKitNumericRawRepresentable {}
extension UIFont.Width: _UIKitNumericRawRepresentable {}
extension UILayoutPriority: _UIKitNumericRawRepresentable {}
extension UIWindow.Level: _UIKitNumericRawRepresentable {}

extension UIContentSizeCategory: Comparable {
    private static let orderedCategories: [Self] = [
        .unspecified, .extraSmall, .small, .medium, .large, .extraLarge, .extraExtraLarge, .extraExtraExtraLarge,
        .accessibilityMedium, .accessibilityLarge, .accessibilityExtraLarge, .accessibilityExtraExtraLarge,
        .accessibilityExtraExtraExtraLarge
    ]

    private var rank: Int { Self.orderedCategories.firstIndex(of: self) ?? 0 }

    public var isAccessibilityCategory: Bool { rank >= Self.accessibilityMedium.rank }
    public static func < (left: Self, right: Self) -> Bool { left.rank < right.rank }
    public static func <= (left: Self, right: Self) -> Bool { left.rank <= right.rank }
    public static func > (left: Self, right: Self) -> Bool { left.rank > right.rank }
    public static func >= (left: Self, right: Self) -> Bool { left.rank >= right.rank }
}

extension UIFont.TextStyle {
    public var metrics: UIFontMetrics { UIFontMetrics(forTextStyle: self) }
}

