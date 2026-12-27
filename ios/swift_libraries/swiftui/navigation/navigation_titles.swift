// Supplies a page's title, subtitle, back button, and rename action.
//
// Used by navigation pages and by programs that rename their contents.
// Uses the page preferences and the environment for rename buttons.
//
// Main parts, in order: title modes, title modifiers, rename actions, and scene padding.

import UIKit

public struct NavigationBarItem: Sendable {
    public enum TitleDisplayMode: Hashable, Sendable {
        case automatic, inline, large

        var toolbarMode: ToolbarTitleDisplayMode {
            switch self {
            case .automatic: return .automatic
            case .inline: return .inline
            case .large: return .large
            }
        }
    }
}

extension View {
    nonisolated public func navigationTitle(_ title: Text) -> some View {
        return modifier(NavigationChromeModifier { chrome, environment in
            chrome.title = title._resolveText(in: environment)
            chrome.titleBinding = nil
        })
    }

    nonisolated public func navigationTitle(_ titleKey: LocalizedStringKey) -> some View {
        return navigationTitle(Text(titleKey))
    }

    @_disfavoredOverload
    nonisolated public func navigationTitle<Title: StringProtocol>(_ title: Title) -> some View {
        return navigationTitle(Text(title))
    }

    nonisolated public func navigationTitle(_ title: Binding<String>) -> some View {
        return modifier(NavigationChromeModifier { chrome, _ in
            chrome.title = title.wrappedValue
            chrome.titleBinding = title
        })
    }

    nonisolated public func navigationSubtitle(_ subtitle: Text) -> some View {
        return modifier(NavigationChromeModifier { chrome, environment in
            chrome.subtitle = subtitle._resolveText(in: environment)
        })
    }

    nonisolated public func navigationSubtitle(_ subtitleKey: LocalizedStringKey) -> some View {
        return navigationSubtitle(Text(subtitleKey))
    }

    @_disfavoredOverload
    nonisolated public func navigationSubtitle<Title: StringProtocol>(_ subtitle: Title) -> some View {
        return navigationSubtitle(Text(subtitle))
    }

    nonisolated public func navigationBarTitle(_ title: Text) -> some View { return navigationTitle(title) }
    nonisolated public func navigationBarTitle(_ titleKey: LocalizedStringKey) -> some View {
        return navigationTitle(titleKey)
    }

    @_disfavoredOverload
    nonisolated public func navigationBarTitle<Title: StringProtocol>(_ title: Title) -> some View {
        return navigationTitle(title)
    }

    nonisolated public func navigationBarTitle(
        _ title: Text, displayMode: NavigationBarItem.TitleDisplayMode
    ) -> some View { return navigationTitle(title).navigationBarTitleDisplayMode(displayMode) }

    nonisolated public func navigationBarTitle(
        _ titleKey: LocalizedStringKey, displayMode: NavigationBarItem.TitleDisplayMode
    ) -> some View { return navigationBarTitle(Text(titleKey), displayMode: displayMode) }

    @_disfavoredOverload
    nonisolated public func navigationBarTitle<Title: StringProtocol>(
        _ title: Title, displayMode: NavigationBarItem.TitleDisplayMode
    ) -> some View { return navigationBarTitle(Text(title), displayMode: displayMode) }

    nonisolated public func navigationBarTitleDisplayMode(
        _ displayMode: NavigationBarItem.TitleDisplayMode
    ) -> some View { return toolbarTitleDisplayMode(displayMode.toolbarMode) }

    nonisolated public func navigationBarBackButtonHidden(_ hidesBackButton: Bool = true) -> some View {
        return modifier(NavigationChromeModifier { chrome, _ in chrome.hidesBack = hidesBackButton })
    }

    nonisolated public func navigationBarItems<Leading: View>(leading: Leading) -> some View {
        return toolbar { ToolbarItemGroup(placement: .navigationBarLeading) { leading } }
    }

    nonisolated public func navigationBarItems<Trailing: View>(trailing: Trailing) -> some View {
        return toolbar { ToolbarItemGroup(placement: .navigationBarTrailing) { trailing } }
    }

    nonisolated public func navigationBarItems<Leading: View, Trailing: View>(
        leading: Leading, trailing: Trailing
    ) -> some View {
        return navigationBarItems(leading: leading).navigationBarItems(trailing: trailing)
    }

    nonisolated public func statusBarHidden(_ hidden: Bool = true) -> some View { return _statusBar(hidden: hidden) }

    nonisolated public func _statusBar(hidden: Bool) -> some View {
        return modifier(NavigationChromeModifier { chrome, _ in chrome.hidesStatus = hidden })
    }

    nonisolated public func assistiveAccessNavigationIcon(_ icon: Image) -> some View {
        return modifier(NavigationChromeModifier { chrome, environment in
            chrome.assistiveIcon = icon.resolved(environment)
        })
    }

    nonisolated public func assistiveAccessNavigationIcon(systemImage: String) -> some View {
        return assistiveAccessNavigationIcon(Image(systemName: systemImage))
    }
}

private struct NavigationRenameKey: EnvironmentKey {
    static let defaultValue: RenameAction? = nil
}

public struct RenameAction {
    let action: () -> Void
    public func callAsFunction() { action() }
}

extension EnvironmentValues {
    public var rename: RenameAction? { return self[NavigationRenameKey.self] }
}

nonisolated public struct RenameButton<Label: View>: View {
    @Environment(\.rename) private var rename
    private let label: Label

    public init() where Label == SwiftUI.Label<Text, Image> {
        label = SwiftUI.Label("Rename", systemImage: "pencil")
    }

    public var body: some View {
        return Button { rename?() } label: { label }.disabled(rename == nil)
    }
}

extension View {
    nonisolated public func renameAction(_ action: @escaping () -> Void) -> some View {
        let action = RenameAction(action: action)
        return environment(\.[setting: SettingKind<NavigationRenameKey>()], action)
            .modifier(NavigationChromeModifier { chrome, _ in chrome.rename = action })
    }

    nonisolated public func renameAction(_ isFocused: FocusState<Bool>.Binding) -> some View {
        return renameAction { isFocused.wrappedValue = true }
    }
}

public struct ScenePadding: Equatable, Sendable {
    let followsBar: Bool
    public static let minimum = Self(followsBar: false)
    public static let navigationBar = Self(followsBar: true)
}

private nonisolated struct NavigationScenePadding: ViewModifier {
    typealias Body = Never
    let kind: ScenePadding
    let edges: Edge.Set

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let margins = onMain { inputs.environment[NavigationPageKey.self]?.page?.viewIfLoaded?.layoutMargins }
        let horizontal: CGFloat = inputs.environment.horizontalSizeClass == .regular ? 20 : 16
        let leading = value.kind.followsBar ? margins?.left ?? horizontal : horizontal
        let trailing = value.kind.followsBar ? margins?.right ?? horizontal : horizontal
        let insets = EdgeInsets(top: value.edges.contains(.top) ? 16 : 0,
                                leading: value.edges.contains(.leading) ? leading : 0,
                                bottom: value.edges.contains(.bottom) ? 16 : 0,
                                trailing: value.edges.contains(.trailing) ? trailing : 0)
        return _PaddingLayout._makeView(
            modifier: _GraphValue(_PaddingLayout(edges: value.edges, insets: insets)), inputs: inputs, body: body)
    }
}

extension View {
    nonisolated public func scenePadding(_ edges: Edge.Set = .all) -> some View {
        return scenePadding(.minimum, edges: edges)
    }

    nonisolated public func scenePadding(_ padding: ScenePadding, edges: Edge.Set = .all) -> some View {
        return modifier(NavigationScenePadding(kind: padding, edges: edges))
    }
}

nonisolated public struct NavigationControlGroupStyle: ControlGroupStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        return HStack(spacing: 8) { configuration.content }
    }
}
