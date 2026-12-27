// Describes which size hints a hosting controller sends to UIKit.
//
// Used by UIHostingController and its callers.
// Uses option flags so a caller can request both size hints.
//
// Main parts, in order: the size options.

public struct UIHostingControllerSizingOptions: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }

    public static let preferredContentSize = Self(rawValue: 1)
    public static let intrinsicContentSize = Self(rawValue: 2)
}
