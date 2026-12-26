// Sets the badges shown next to row labels.
//
// Used by list rows and programs that attach badges.
// Uses Text so a badge follows the program's fonts and language.
//
// Main parts, in order: prominence, the row trait, and badge modifiers.

import Foundation

public struct BadgeProminence: Hashable, Sendable {
    private let order: Int
    public static let decreased = Self(order: -1)
    public static let standard = Self(order: 0)
    public static let increased = Self(order: 1)
}

private struct BadgeProminenceKey: EnvironmentKey { static let defaultValue = BadgeProminence.standard }
struct ListBadgeKey: _ViewTraitKey { static let defaultValue: Text? = nil }

extension EnvironmentValues {
    public var badgeProminence: BadgeProminence {
        get { self[BadgeProminenceKey.self] }
        set { self[BadgeProminenceKey.self] = newValue }
    }
}

extension View {
    nonisolated public func badge(_ count: Int) -> some View {
        return badge(count == 0 ? nil : Text(count.formatted()))
    }

    nonisolated public func badge(_ label: Text?) -> some View {
        return _trait(ListBadgeKey.self, label).tabBadge(label)
    }

    @_disfavoredOverload
    nonisolated public func badge<Label: StringProtocol>(_ label: Label?) -> some View {
        return badge(label.map { Text(verbatim: String($0)) })
    }

    nonisolated public func badge(_ key: LocalizedStringKey?) -> some View {
        return badge(key.map { Text($0) })
    }

    @_disfavoredOverload
    nonisolated public func badge(_ resource: LocalizedStringResource?) -> some View {
        return badge(resource.map { Text(String(localized: $0)) })
    }

    nonisolated public func badgeProminence(_ prominence: BadgeProminence) -> some View {
        return environment(\.badgeProminence, prominence)
    }
}
