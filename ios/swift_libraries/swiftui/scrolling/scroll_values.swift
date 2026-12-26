// The values that scrolled views are described with: where they are, what they do, and how they should behave.
//
// Used by programs, and by `ScrolledArea`, which fills them in and follows them.
//
// Main parts, in order: `ScrollPhase` and `ScrollGeometry`, and the small choices a program can make.

import CoreGraphics

/// What a scrolled view is doing now.
@frozen
public enum ScrollPhase: Hashable, Sendable, CustomDebugStringConvertible {
    case idle
    case tracking
    case interacting
    case decelerating
    case animating

    public var isScrolling: Bool { return self != .idle }

    public var debugDescription: String {
        switch self {
        case .idle: return "idle"
        case .tracking: return "tracking"
        case .interacting: return "interacting"
        case .decelerating: return "decelerating"
        case .animating: return "animating"
        }
    }
}

public struct ScrollGeometry: Equatable, Sendable, CustomDebugStringConvertible {
    public var contentOffset: CGPoint
    public var contentSize: CGSize
    public var contentInsets: EdgeInsets
    /// The room for the content, without what the insets take.
    public var containerSize: CGSize

    public init(contentOffset: CGPoint, contentSize: CGSize, contentInsets: EdgeInsets, containerSize: CGSize) {
        self.contentOffset = contentOffset
        self.contentSize = contentSize
        self.contentInsets = contentInsets
        self.containerSize = containerSize
    }

    public var bounds: CGRect {
        return CGRect(
            contentOffset.x, contentOffset.y, containerSize.width + contentInsets.width,
            containerSize.height + contentInsets.height)
    }
    public var visibleRect: CGRect { return bounds }

    public var debugDescription: String {
        return "ScrollGeometry(contentOffset: \(contentOffset), contentSize: \(contentSize), "
            + "contentInsets: \(contentInsets), containerSize: \(containerSize))"
    }
}

public struct ScrollPhaseChangeContext {
    public let geometry: ScrollGeometry
    /// How fast it goes, in points a thousandth of a second, while that is known.
    public let velocity: CGVector?
}

public struct ScrollIndicatorVisibility: Equatable {
    enum Kind {
        case automatic
        case visible
        case hidden
        case never
    }
    let kind: Kind

    public static var automatic: ScrollIndicatorVisibility { return .init(kind: .automatic) }
    public static var visible: ScrollIndicatorVisibility { return .init(kind: .visible) }
    public static var hidden: ScrollIndicatorVisibility { return .init(kind: .hidden) }
    public static var never: ScrollIndicatorVisibility { return .init(kind: .never) }

    var isShown: Bool { return kind == .automatic || kind == .visible }
}

public struct ScrollBounceBehavior: Sendable {
    enum Kind {
        case automatic
        case always
        case basedOnSize
    }
    let kind: Kind

    public static var automatic: ScrollBounceBehavior { return .init(kind: .automatic) }
    public static var always: ScrollBounceBehavior { return .init(kind: .always) }
    public static var basedOnSize: ScrollBounceBehavior { return .init(kind: .basedOnSize) }
}

/// Whether other ways to scroll than a finger count; a phone has none of them.
public struct ScrollInputBehavior: Sendable, Equatable {
    private let kind: Int
    public static let automatic = ScrollInputBehavior(kind: 0)
    public static let enabled = ScrollInputBehavior(kind: 1)
    public static let disabled = ScrollInputBehavior(kind: 2)
}

public struct ScrollInputKind: Sendable, Equatable {
    private let kind: Int
    private var axes: Int8 = 3
    public static let handGestureShortcut = ScrollInputKind(kind: 0)
    public static let look = ScrollInputKind(kind: 1)
    public static func look(axes: Axis.Set) -> ScrollInputKind { return .init(kind: 1, axes: axes.rawValue) }
}

/// What an anchor of a scrolled view is for.
public struct ScrollAnchorRole: Hashable, Sendable {
    private let kind: Int
    public static var initialOffset: ScrollAnchorRole { return .init(kind: 0) }
    public static var sizeChanges: ScrollAnchorRole { return .init(kind: 1) }
    public static var alignment: ScrollAnchorRole { return .init(kind: 2) }
}

/// How content fades out under a bar. The look of the iPhones we stand for has none.
public struct ScrollEdgeEffectStyle: Hashable, Sendable {
    private let kind: Int
    public static var automatic: ScrollEdgeEffectStyle { return .init(kind: 0) }
    public static var hard: ScrollEdgeEffectStyle { return .init(kind: 1) }
    public static var soft: ScrollEdgeEffectStyle { return .init(kind: 2) }
}

public struct ScrollDismissesKeyboardMode: Hashable, Sendable {
    enum Kind {
        case automatic
        case immediately
        case interactively
        case never
    }
    let kind: Kind

    public static var automatic: ScrollDismissesKeyboardMode { return .init(kind: .automatic) }
    public static var immediately: ScrollDismissesKeyboardMode { return .init(kind: .immediately) }
    public static var interactively: ScrollDismissesKeyboardMode { return .init(kind: .interactively) }
    public static var never: ScrollDismissesKeyboardMode { return .init(kind: .never) }
}

public struct ScrollContentOffsetAdjustmentBehavior {
    let isDisabled: Bool
    public static var automatic: ScrollContentOffsetAdjustmentBehavior { return .init(isDisabled: false) }
    public static var disabled: ScrollContentOffsetAdjustmentBehavior { return .init(isDisabled: true) }
}

private struct TargetAnchorKey: TransactionKey { static var defaultValue: UnitPoint? { return nil } }
private struct KeepsVelocityKey: TransactionKey { static var defaultValue: Bool { return false } }
private struct AdjustmentKey: TransactionKey {
    static var defaultValue: ScrollContentOffsetAdjustmentBehavior { return .automatic }
}

extension Transaction {
    /// Where the view lies that a change has the content scroll to.
    public var scrollTargetAnchor: UnitPoint? {
        get { return self[TargetAnchorKey.self] }
        set { self[TargetAnchorKey.self] = newValue }
    }
    /// Whether content that was thrown goes on moving after a change of its place.
    public var scrollPositionUpdatePreservesVelocity: Bool {
        get { return self[KeepsVelocityKey.self] }
        set { self[KeepsVelocityKey.self] = newValue }
    }
    /// Whether the content stays where it is seen when views above change their size.
    public var scrollContentOffsetAdjustmentBehavior: ScrollContentOffsetAdjustmentBehavior {
        get { return self[AdjustmentKey.self] }
        set { self[AdjustmentKey.self] = newValue }
    }
}

/// The room that a view can keep the margins of.
public struct ContentMarginGuide {
    /// The scrolled view or the screen that it is in.
    public static var container: ContentMarginGuide { return ContentMarginGuide() }
}

/// What margins of a scrolled view are for.
public struct ContentMarginPlacement {
    enum Kind {
        case automatic
        case content
        case indicators
    }
    let kind: Kind

    public static var automatic: ContentMarginPlacement { return .init(kind: .automatic) }
    public static var scrollContent: ContentMarginPlacement { return .init(kind: .content) }
    public static var scrollIndicators: ContentMarginPlacement { return .init(kind: .indicators) }
}
