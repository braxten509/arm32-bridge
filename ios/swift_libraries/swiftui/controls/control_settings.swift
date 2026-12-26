// Carries sizes and prominence settings shared by controls.
//
// Used by SwiftUI controls and their view modifiers.
// Uses environment keys to pass settings down the view tree.
//
// Main parts, in order: control sizes, background prominence, and shared settings.

import CoreGraphics
import UIKit

public enum ControlSize: CaseIterable, Hashable, Comparable, Sendable {
    case mini
    case small
    case regular
    case large
    case extraLarge

    public static func < (lhs: Self, rhs: Self) -> Bool {
        return lhs.buttonHeight < rhs.buttonHeight
    }

    var buttonHeight: CGFloat {
        switch self {
        case .mini: return 24
        case .small: return 28
        case .regular: return 36
        case .large: return 48
        case .extraLarge: return 56
        }
    }
}

public struct BackgroundProminence: Hashable, Sendable {
    private let increasedContrast: Bool
    public static let standard = Self(increasedContrast: false)
    public static let increased = Self(increasedContrast: true)
}

private struct ControlSizeSetting: EnvironmentKey {
    static let defaultValue = ControlSize.regular
}

private struct BackgroundProminenceSetting: EnvironmentKey {
    static let defaultValue = BackgroundProminence.standard
}

extension View {
    /// Turns touch off for the view and all in it; nothing inside can turn it on again.
    @inlinable nonisolated public func disabled(_ disabled: Bool) -> some View {
        return modifier(
            _EnvironmentKeyTransformModifier(keyPath: \.isEnabled, transform: { $0 = $0 && !disabled }))
    }
}

extension EnvironmentValues {
    public var controlSize: ControlSize {
        get { self[ControlSizeSetting.self] }
        set { self[ControlSizeSetting.self] = newValue }
    }

    public var backgroundProminence: BackgroundProminence {
        get { self[BackgroundProminenceSetting.self] }
        set { self[BackgroundProminenceSetting.self] = newValue }
    }

    var controlLabelsHidden: Bool { return labelsVisibility == .hidden }

    var controlTint: UIColor? {
        return drawingTint?.paint(in: self).color?.uiColor
    }
}

extension View {
    nonisolated public func controlSize(_ controlSize: ControlSize) -> some View {
        return environment(\.controlSize, controlSize)
    }

    nonisolated public func controlSize<Range: RangeExpression>(_ range: Range) -> some View
    where Range.Bound == ControlSize {
        return transformEnvironment(\.controlSize) { value in
            guard !range.contains(value) else { return }
            let choices = ControlSize.allCases.filter { range.contains($0) }
            guard let smallest = choices.first, let largest = choices.last else { return }
            value = value < smallest ? smallest : largest
        }
    }
}
