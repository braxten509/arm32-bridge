// Defines the traits and settings used to describe an accessible element.
//
// Used by accessibility modifiers and focus bindings.
// Uses UIKit traits and notification settings.
//
// Main parts, in order: traits, technologies, element kinds, and actions.

import UIKit

public struct AccessibilityTraits: OptionSet {
    public let rawValue: UInt64
    public init(rawValue: UInt64) { self.rawValue = rawValue }
    public init() { self.init(rawValue: 0) }

    public static let isButton = Self(rawValue: UIAccessibilityTraits.button.rawValue)
    public static let isLink = Self(rawValue: UIAccessibilityTraits.link.rawValue)
    public static let isImage = Self(rawValue: UIAccessibilityTraits.image.rawValue)
    public static let isSelected = Self(rawValue: UIAccessibilityTraits.selected.rawValue)
    public static let playsSound = Self(rawValue: UIAccessibilityTraits.playsSound.rawValue)
    public static let isKeyboardKey = Self(rawValue: UIAccessibilityTraits.keyboardKey.rawValue)
    public static let isStaticText = Self(rawValue: UIAccessibilityTraits.staticText.rawValue)
    public static let isSummaryElement = Self(rawValue: UIAccessibilityTraits.summaryElement.rawValue)
    public static let updatesFrequently = Self(rawValue: UIAccessibilityTraits.updatesFrequently.rawValue)
    public static let startsMediaSession = Self(rawValue: UIAccessibilityTraits.startsMediaSession.rawValue)
    public static let allowsDirectInteraction = Self(rawValue: UIAccessibilityTraits.allowsDirectInteraction.rawValue)
    public static let causesPageTurn = Self(rawValue: UIAccessibilityTraits.causesPageTurn.rawValue)
    public static let isHeader = Self(rawValue: UIAccessibilityTraits.header.rawValue)
    public static let isSearchField = Self(rawValue: UIAccessibilityTraits.searchField.rawValue)
    public static let isTabBar = Self(rawValue: UIAccessibilityTraits.tabBar.rawValue)
    public static let isToggle = Self(rawValue: 1 << 50)
    public static let isModal = Self(rawValue: 1 << 63)
}

public struct AccessibilityTechnologies: OptionSet {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public init() { self.init(rawValue: 0) }
    public static let voiceOver = Self(rawValue: 1)
    public static let switchControl = Self(rawValue: 2)
}

public struct AccessibilityChildBehavior: Hashable {
    enum Mode: Hashable { case ignore, contain, combine }
    let mode: Mode
    public static let ignore = Self(mode: .ignore)
    public static let contain = Self(mode: .contain)
    public static let combine = Self(mode: .combine)
}

public struct AccessibilityDirectTouchOptions: OptionSet {
    public let rawValue: UInt
    public init(rawValue: UInt) { self.rawValue = rawValue }
    public static let requiresActivation = Self(rawValue: 1)
    public static let silentOnTouch = Self(rawValue: 2)
}

public enum AccessibilityAdjustmentDirection: Hashable {
    case increment, decrement
}

@frozen public enum AccessibilityLabeledPairRole: Hashable {
    case label, content
}

public struct AccessibilityZoomGestureAction {
    @frozen public enum Direction: Hashable { case zoomIn, zoomOut }
    public let direction: Direction
    public let location: UnitPoint
    public let point: CGPoint
}

public struct AccessibilityActionKind: Equatable, Sendable {
    enum Mode: Equatable, Sendable { case activate, escape, magicTap, named(String) }
    let mode: Mode
    public static let `default` = Self(mode: .activate)
    public static let escape = Self(mode: .escape)
    public static let magicTap = Self(mode: .magicTap)
    public static let delete = Self(mode: .named("Delete"))
    public static let showMenu = Self(mode: .named("Show Menu"))
}

public struct AccessibilityActionCategory: Equatable, Sendable {
    let name: String
    public init(_ name: some StringProtocol) { self.name = String(name) }
    public static let `default` = Self("")
    public static let edit = Self("Edit")
}
