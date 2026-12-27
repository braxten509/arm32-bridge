// The quick action that outlines the view it belongs to.
//
// Used by programs that offer a quick action.
// Uses the quick action styles of `accessibility_content.swift`.
//
// Main parts, in order: the style and its short name.

public struct AccessibilityQuickActionOutlineStyle: AccessibilityQuickActionStyle {
    @usableFromInline init() {}
    public static var _style: _AccessibilityQuickActionStyle { return .init(announcesPrompt: false) }
}

extension AccessibilityQuickActionStyle where Self == AccessibilityQuickActionOutlineStyle {
    public static var outline: Self { return Self() }
}
