// Lets containers set label visibility and reserve room for icons.
//
// Used by Label, control labels, and section headers.
// Uses the shared environment to pass choices to views below.
//
// Main parts, in order: prominence, label settings, and view modifiers.

import CoreGraphics

public struct Prominence: Hashable, Sendable {
    private let value: Int
    public static let standard = Self(value: 0)
    public static let increased = Self(value: 1)
}

private struct HeaderProminenceKey: EnvironmentKey { static let defaultValue = Prominence.standard }
private struct LabelsVisibilityKey: EnvironmentKey { static let defaultValue = Visibility.automatic }
private struct LabelSpacingKey: EnvironmentKey { static let defaultValue: CGFloat? = nil }
private struct LabelIconWidthKey: EnvironmentKey { static let defaultValue: CGFloat? = nil }

extension EnvironmentValues {
    public var headerProminence: Prominence {
        get { self[HeaderProminenceKey.self] }
        set { self[HeaderProminenceKey.self] = newValue }
    }
    public var labelsVisibility: Visibility {
        get { self[LabelsVisibilityKey.self] }
        set { self[LabelsVisibilityKey.self] = newValue }
    }
    public var labelIconToTitleSpacing: CGFloat? { self[LabelSpacingKey.self] }
    public var labelReservedIconWidth: CGFloat? { self[LabelIconWidthKey.self] }
}

private extension EnvironmentValues {
    var storedLabelSpacing: CGFloat? {
        get { self[LabelSpacingKey.self] }
        set { self[LabelSpacingKey.self] = newValue }
    }
}

private extension EnvironmentValues {
    var storedLabelIconWidth: CGFloat? {
        get { self[LabelIconWidthKey.self] }
        set { self[LabelIconWidthKey.self] = newValue }
    }
}

extension View {
    nonisolated public func headerProminence(_ prominence: Prominence) -> some View {
        environment(\.headerProminence, prominence)
    }
    nonisolated public func labelsVisibility(_ visibility: Visibility) -> some View {
        environment(\.labelsVisibility, visibility)
    }
    nonisolated public func labelsHidden() -> some View { labelsVisibility(.hidden) }
    nonisolated public func labelIconToTitleSpacing(_ value: CGFloat) -> some View {
        environment(\.storedLabelSpacing, value)
    }
    nonisolated public func labelReservedIconWidth(_ value: CGFloat) -> some View {
        environment(\.storedLabelIconWidth, value)
    }
}
