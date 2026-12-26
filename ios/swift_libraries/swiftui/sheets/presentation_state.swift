// Keeps the settings and dismissal action of a presented screen.
//
// Used by sheets, popovers, and the views they show.
// Uses environment values and transaction keys.
//
// Main parts, in order: dismissal, adaptations, and detents.

import CoreGraphics
import Foundation

public struct PresentationMode {
    private var presented: Bool
    private let close: (() -> Void)?

    init(presented: Bool = false, close: (() -> Void)? = nil) {
        self.presented = presented
        self.close = close
    }

    public var isPresented: Bool { return presented }

    public mutating func dismiss() {
        guard presented else { return }
        presented = false
        close?()
    }
}

private struct PresentationModeKey: EnvironmentKey {
    static let defaultValue = Binding.constant(PresentationMode())
}

extension EnvironmentValues {
    public var isPresented: Bool { return presentationMode.wrappedValue.isPresented }

    public var presentationMode: Binding<PresentationMode> { return self[PresentationModeKey.self] }

    mutating func setPresentation(_ mode: Binding<PresentationMode>, close: @escaping () -> Void) {
        self[PresentationModeKey.self] = mode
        setLeave(close)
    }
}

public struct DismissBehavior: Sendable {
    let isDestructive: Bool
    public static let interactive = Self(isDestructive: false)
    public static let destructive = Self(isDestructive: true)
}

private struct PresentationDismissBehaviorKey: TransactionKey {
    static let defaultValue = DismissBehavior.interactive
}

extension Transaction {
    public var dismissBehavior: DismissBehavior {
        get { return self[PresentationDismissBehaviorKey.self] }
        set { self[PresentationDismissBehaviorKey.self] = newValue }
    }
}

public struct PresentationAdaptation: Sendable, Equatable {
    enum Kind: Sendable { case automatic, none, popover, sheet, fullScreenCover }
    let kind: Kind
    public static var automatic: Self { return Self(kind: .automatic) }
    public static var none: Self { return Self(kind: .none) }
    public static var popover: Self { return Self(kind: .popover) }
    public static var sheet: Self { return Self(kind: .sheet) }
    public static var fullScreenCover: Self { return Self(kind: .fullScreenCover) }
}

public struct PresentationContentInteraction: Equatable, Sendable {
    enum Kind: Sendable { case automatic, resizes, scrolls }
    let kind: Kind
    public static var automatic: Self { return Self(kind: .automatic) }
    public static var resizes: Self { return Self(kind: .resizes) }
    public static var scrolls: Self { return Self(kind: .scrolls) }
}

public struct PresentationBackgroundInteraction: Sendable {
    enum Kind: Sendable { case automatic, enabled, through(PresentationDetent), disabled }
    let kind: Kind
    public static var automatic: Self { return Self(kind: .automatic) }
    public static var enabled: Self { return Self(kind: .enabled) }
    public static func enabled(upThrough detent: PresentationDetent) -> Self { return Self(kind: .through(detent)) }
    public static var disabled: Self { return Self(kind: .disabled) }
}

public struct PresentationPlacement: Hashable, Sendable {
    enum Kind: Sendable { case automatic, leading, center, trailing }
    let kind: Kind
    public static let automatic = Self(kind: .automatic)
    public static let leading = Self(kind: .leading)
    public static let center = Self(kind: .center)
    public static let trailing = Self(kind: .trailing)
}

public enum PopoverAttachmentAnchor {
    case rect(Anchor<CGRect>.Source)
    case point(UnitPoint)
}

public protocol CustomPresentationDetent {
    static func height(in context: Context) -> CGFloat?
}

extension CustomPresentationDetent {
    public typealias Context = PresentationDetent.Context
}

public struct PresentationDetent: Hashable, Sendable {
    enum Kind: Hashable, Sendable {
        case medium, large, fraction(CGFloat), height(CGFloat), custom(ObjectIdentifier)
    }

    let kind: Kind
    private var resolve: (@Sendable (Context) -> CGFloat?)?

    public static let medium = Self(kind: .medium)
    public static let large = Self(kind: .large)
    public static func fraction(_ fraction: CGFloat) -> Self { return Self(kind: .fraction(fraction)) }
    public static func height(_ height: CGFloat) -> Self { return Self(kind: .height(height)) }
    public static func custom<D: CustomPresentationDetent>(_ type: D.Type) -> Self {
        return Self(kind: .custom(ObjectIdentifier(type)), resolve: { type.height(in: $0) })
    }

    @dynamicMemberLookup
    public struct Context {
        public let maxDetentValue: CGFloat
        let environment: EnvironmentValues

        public subscript<T>(dynamicMember keyPath: KeyPath<EnvironmentValues, T>) -> T {
            return environment[keyPath: keyPath]
        }
    }

    public static func == (first: Self, second: Self) -> Bool { return first.kind == second.kind }
    public func hash(into hasher: inout Hasher) { hasher.combine(kind) }

    func height(in context: Context) -> CGFloat? {
        switch kind {
        case .medium: return context.maxDetentValue / 2
        case .large: return context.maxDetentValue
        case .fraction(let ratio): return ratio * context.maxDetentValue
        case .height(let height): return height
        case .custom: return resolve?(context)
        }
    }
}
