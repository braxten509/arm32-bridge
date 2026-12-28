// What a widget's views can read about where they are shown, and the changes they can ask for.
//
// Used by widgets' views; `widget_host.swift` sets the values before it draws them.
// Uses SwiftUI's environment and preferences.
//
// Main parts, in order: rendering modes and looks, the environment values, and the view modifiers.

import Foundation
import SwiftUI

public struct WidgetRenderingMode: Equatable, CustomStringConvertible {
    let name: String

    public static let fullColor = WidgetRenderingMode(name: "fullColor")
    public static let accented = WidgetRenderingMode(name: "accented")
    public static let vibrant = WidgetRenderingMode(name: "vibrant")

    public var description: String { name }

    public static func == (a: WidgetRenderingMode, b: WidgetRenderingMode) -> Bool { a.name == b.name }
}

public struct WidgetAccentedRenderingMode: Hashable {
    let name: String

    public static let accented = WidgetAccentedRenderingMode(name: "accented")
    public static let desaturated = WidgetAccentedRenderingMode(name: "desaturated")
    public static let accentedDesaturated = WidgetAccentedRenderingMode(name: "accentedDesaturated")
    public static let fullColor = WidgetAccentedRenderingMode(name: "fullColor")
}

public struct WidgetMountingStyle: Sendable, Hashable {
    let name: String

    public static let elevated = WidgetMountingStyle(name: "elevated")
    public static let recessed = WidgetMountingStyle(name: "recessed")
}

public struct LevelOfDetail: Equatable {
    let kind: Int

    public static let `default` = LevelOfDetail(kind: 0)
    public static let simplified = LevelOfDetail(kind: 1)

    public static func == (a: LevelOfDetail, b: LevelOfDetail) -> Bool { a.kind == b.kind }
}

private struct WidgetFamilyKey: EnvironmentKey {
    static let defaultValue = WidgetFamily.systemMedium
}

private struct WidgetRenderingModeKey: EnvironmentKey {
    static let defaultValue = WidgetRenderingMode.fullColor
}

private struct LevelOfDetailKey: EnvironmentKey {
    static let defaultValue = LevelOfDetail.default
}

private struct WidgetLabelKey: EnvironmentKey {
    static let defaultValue = false
}

private struct ActivityUpdateReducedKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    public var widgetFamily: WidgetFamily { self[WidgetFamilyKey.self] }

    public var widgetRenderingMode: WidgetRenderingMode {
        get { self[WidgetRenderingModeKey.self] }
        set { self[WidgetRenderingModeKey.self] = newValue }
    }

    public var levelOfDetail: LevelOfDetail {
        get { self[LevelOfDetailKey.self] }
        set { self[LevelOfDetailKey.self] = newValue }
    }

    // No Dynamic Island is here to be narrow.
    public var isDynamicIslandLimitedInWidth: Bool { false }

    public var showsWidgetLabel: Bool {
        get { self[WidgetLabelKey.self] }
        set { self[WidgetLabelKey.self] = newValue }
    }

    public var isActivityUpdateReduced: Bool {
        get { self[ActivityUpdateReducedKey.self] }
        set { self[ActivityUpdateReducedKey.self] = newValue }
    }

    @usableFromInline
    internal struct ShowsActivityBackgroundKey: EnvironmentKey {
        @usableFromInline internal static var defaultValue: Bool = true
    }

    @usableFromInline
    internal struct ActivityFullScreenKey: EnvironmentKey {
        @usableFromInline internal static var defaultValue: Bool = false
    }

    @usableFromInline
    internal struct ShowsWidgetBackgroundKey: EnvironmentKey {
        @usableFromInline internal static var defaultValue: Bool = true
    }

    @usableFromInline
    internal struct WidgetContentMarginsKey: EnvironmentKey {
        @usableFromInline internal static var defaultValue: EdgeInsets { EdgeInsets() }
    }

    public var widgetContentMargins: EdgeInsets { self[WidgetContentMarginsKey.self] }

    public var showsWidgetContainerBackground: Bool { self[ShowsWidgetBackgroundKey.self] }

    public var isActivityFullscreen: Bool { self[ActivityFullScreenKey.self] }

    var _gamebridgeWidgetFamily: WidgetFamily {
        get { self[WidgetFamilyKey.self] }
        set { self[WidgetFamilyKey.self] = newValue }
    }

    var _gamebridgeWidgetMargins: EdgeInsets {
        get { self[WidgetContentMarginsKey.self] }
        set { self[WidgetContentMarginsKey.self] = newValue }
    }
}

extension ContainerBackgroundPlacement {
    public static var widget: ContainerBackgroundPlacement { ._gamebridgeWidget }
}

/// The link a widget's touch opens, as its views name it.
struct WidgetLinkKey: PreferenceKey {
    static var defaultValue: URL? { nil }

    static func reduce(value: inout URL?, nextValue: () -> URL?) {
        value = value ?? nextValue()
    }
}

extension View {
    @MainActor public func widgetURL(_ url: URL?) -> some View {
        preference(key: WidgetLinkKey.self, value: url)
    }

    // The home screen shows every widget in full color, so these only matter where Apple tints widgets.
    @MainActor public func widgetAccentable(_ accentable: Bool = true) -> some View { self }

    @MainActor public func widgetCurvesContent(_ curvesContent: Bool = true) -> some View { self }

    @MainActor public func widgetLabel<Label: View>(@ViewBuilder label: () -> Label) -> some View { self }

    @MainActor public func widgetLabel(_ labelKey: LocalizedStringKey) -> some View { self }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor
    public func widgetLabel(_ label: LocalizedStringResource) -> some View {
        widgetLabel {
            Text(label)
        }
    }

    @_disfavoredOverload @MainActor public func widgetLabel<S: StringProtocol>(_ label: S) -> some View { self }

    @MainActor public func activityBackgroundTint(_ color: Color?) -> some View {
        background(color ?? Color.clear)
    }

    @MainActor public func activitySystemActionForegroundColor(_ color: Color?) -> some View { self }

    @MainActor public func dynamicIsland(
        verticalPlacement: DynamicIslandExpandedRegionVerticalPlacement
    ) -> some View {
        self
    }

    @MainActor public func controlWidgetStatus(_ status: Text) -> some View { self }

    @MainActor public func controlWidgetStatus(_ statusKey: LocalizedStringKey) -> some View { self }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor
    public func controlWidgetStatus(_ status: LocalizedStringResource) -> some View {
        controlWidgetStatus(Text(status))
    }

    @_disfavoredOverload @MainActor public func controlWidgetStatus<S: StringProtocol>(_ status: S) -> some View {
        self
    }

    @MainActor public func controlWidgetActionHint(_ hint: Text) -> some View { self }

    @MainActor public func controlWidgetActionHint(_ hintKey: LocalizedStringKey) -> some View { self }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor
    public func controlWidgetActionHint(_ hint: LocalizedStringResource) -> some View {
        controlWidgetActionHint(Text(hint))
    }

    @_disfavoredOverload @MainActor public func controlWidgetActionHint<S: StringProtocol>(_ hint: S) -> some View {
        self
    }
}

extension Image {
    public func widgetAccentedRenderingMode(_ renderingMode: WidgetAccentedRenderingMode?) -> some View { self }
}

/// The soft circle behind the views of a lock screen widget.
public struct AccessoryWidgetBackground: View {
    public init() {}

    public var body: some View { Color.gray.opacity(0.3) }
}
