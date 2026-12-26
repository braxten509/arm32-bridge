// Plays feedback when a view's observed value changes.
//
// Used by sensoryFeedback and spring-loaded controls.
// Uses UIKit's generators and the existing change modifier.
//
// Main parts, in order: feedback values, generators, and spring loading.

import UIKit

public struct SensoryFeedback: Equatable, Sendable {
    private enum Kind: Equatable, Sendable {
        case notification(Int)
        case selection
        case impact(Int, Double)
    }

    public struct Weight: Equatable, Sendable {
        fileprivate let style: Int
        public static let light = Self(style: 0)
        public static let medium = Self(style: 1)
        public static let heavy = Self(style: 2)
    }

    public struct Flexibility: Equatable, Sendable {
        fileprivate let style: Int
        public static let rigid = Self(style: 4)
        public static let soft = Self(style: 3)
        public static let solid = Self(style: 1)
    }

    public struct PressFeedback: Hashable, Sendable {
        fileprivate let style: Int
        public static let button = Self(style: 1)
        public static let buttonIconOnly = Self(style: 0)
        public static let slider = Self(style: 2)
        public static let tab = Self(style: 3)
        public static let toggle = Self(style: 4)
    }

    public struct ReleaseFeedback: Hashable, Sendable {
        fileprivate let style: Int
        public static let slider = Self(style: 0)
    }

    public struct SelectionFeedback: Hashable, Sendable {
        fileprivate let style: Int
        public static let off = Self(style: 0)
        public static let on = Self(style: 1)
        public static let minimum = Self(style: 2)
        public static let maximum = Self(style: 3)
    }

    private let kind: Kind

    public static let success = Self(kind: .notification(0))
    public static let warning = Self(kind: .notification(1))
    public static let error = Self(kind: .notification(2))
    public static let selection = Self(kind: .selection)
    public static let increase = Self(kind: .impact(0, 0.65))
    public static let decrease = Self(kind: .impact(0, 0.5))
    public static let start = Self(kind: .impact(1, 0.7))
    public static let stop = Self(kind: .impact(1, 0.45))
    public static let alignment = Self(kind: .impact(4, 0.4))
    public static let levelChange = Self(kind: .impact(0, 0.85))
    public static let pathComplete = Self(kind: .impact(2, 0.75))
    public static let impact = Self(kind: .impact(1, 1))

    public static func impact(weight: Weight = .medium, intensity: Double = 1) -> Self {
        return Self(kind: .impact(weight.style, intensity))
    }

    public static func impact(flexibility: Flexibility, intensity: Double = 1) -> Self {
        return Self(kind: .impact(flexibility.style, intensity))
    }

    public static func press(_ feedback: PressFeedback) -> Self {
        return Self(kind: .impact(feedback.style == 0 ? 0 : 1, 0.55))
    }

    public static func release(_ feedback: ReleaseFeedback) -> Self {
        return Self(kind: .impact(feedback.style, 0.35))
    }

    public static func selection(_ feedback: SelectionFeedback) -> Self {
        return Self(kind: .impact(feedback.style < 2 ? 0 : 4, 0.4))
    }

    func play() {
        switch kind {
        case let .notification(raw):
            if let kind = UINotificationFeedbackGenerator.FeedbackType(rawValue: raw) {
                UINotificationFeedbackGenerator().notificationOccurred(kind)
            }
        case .selection:
            UISelectionFeedbackGenerator().selectionChanged()
        case let .impact(raw, intensity):
            if let style = UIImpactFeedbackGenerator.FeedbackStyle(rawValue: raw) {
                UIImpactFeedbackGenerator(style: style).impactOccurred(intensity: CGFloat(max(0, min(1, intensity))))
            }
        }
    }
}

public struct SpringLoadingBehavior: Hashable, Sendable {
    private let mode: Int
    public static let automatic = Self(mode: 0)
    public static let disabled = Self(mode: 1)
    public static let enabled = Self(mode: 2)
}

private struct SpringLoadingSetting: EnvironmentKey {
    static let defaultValue = SpringLoadingBehavior.automatic
}

extension EnvironmentValues {
    public var springLoadingBehavior: SpringLoadingBehavior { return self[SpringLoadingSetting.self] }

    fileprivate var springLoadingSetting: SpringLoadingBehavior {
        get { return self[SpringLoadingSetting.self] }
        set { self[SpringLoadingSetting.self] = newValue }
    }
}

extension View {
    nonisolated public func sensoryFeedback<T: Equatable>(_ feedback: SensoryFeedback, trigger: T) -> some View {
        return sensoryFeedback(trigger: trigger) { _, _ in feedback }
    }

    nonisolated public func sensoryFeedback<T: Equatable>(
        _ feedback: SensoryFeedback, trigger: T, condition: @escaping (T, T) -> Bool
    ) -> some View {
        return sensoryFeedback(trigger: trigger) { before, after in condition(before, after) ? feedback : nil }
    }

    nonisolated public func sensoryFeedback<T: Equatable>(
        trigger: T, _ feedback: @escaping (T, T) -> SensoryFeedback?
    ) -> some View {
        return onChange(of: trigger) { before, after in feedback(before, after)?.play() }
    }

    nonisolated public func springLoadingBehavior(_ behavior: SpringLoadingBehavior) -> some View {
        return environment(\.springLoadingSetting, behavior)
    }
}
