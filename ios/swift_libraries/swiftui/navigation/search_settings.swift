// Connects search fields, suggestions, scope choices, and focus to the view tree.
//
// Used by searchable pages and by views within their results.
// Uses environment values and page preferences.
//
// Main parts, in order: placements, search records, field attachment, and search modifiers.

import UIKit

public struct SearchFieldPlacement: Sendable {
    let location: String
    var always = false
    public static let automatic = Self(location: "automatic")
    public static let toolbar = Self(location: "toolbar")
    public static var toolbarPrincipal: Self { return Self(location: "principal") }
    public static var sidebar: Self { return Self(location: "sidebar") }
    public static let navigationBarDrawer = Self(location: "drawer")

    public struct NavigationBarDrawerDisplayMode: Sendable {
        let alwaysVisible: Bool
        public static var automatic: Self { return Self(alwaysVisible: false) }
        public static var always: Self { return Self(alwaysVisible: true) }
    }

    public static func navigationBarDrawer(displayMode: NavigationBarDrawerDisplayMode) -> Self {
        return Self(location: "drawer", always: displayMode.alwaysVisible)
    }
}

public struct SearchSuggestionsPlacement: Equatable, Sendable {
    let value: Int
    public static var automatic: Self { return Self(value: 0) }
    public static var menu: Self { return Self(value: 1) }
    public static var content: Self { return Self(value: 2) }

    public struct Set: OptionSet, Sendable {
        public var rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static var menu: Self { return Self(rawValue: 1) }
        public static var content: Self { return Self(rawValue: 2) }
    }
}

@preconcurrency @MainActor
public struct DismissSearchAction: @unchecked Sendable {
    let dismiss: (() -> Void)?
    public func callAsFunction() { dismiss?() }
}

struct SearchRequest {
    let text: Binding<String>
    var presented: Binding<Bool>?
    let placement: SearchFieldPlacement
    let prompt: Text?
    var tokens: SearchTokenBindings?
}

struct SearchOfferedToken {
    let identity: AnyHashable
    let label: String
    let value: Any
}

struct SearchTokenBindings {
    let current: (EnvironmentValues) -> [SearchOfferedToken]
    let offered: (EnvironmentValues) -> [SearchOfferedToken]
    let remove: (Set<AnyHashable>) -> Void
    let select: (Any) -> Void
}

struct SearchFieldRecord {
    let request: SearchRequest
    unowned let driver: NavigationSearchDriver
    let environment: EnvironmentValues
    let suggestions: _ViewOutputs
}

struct SearchPageSettings {
    var field: SearchFieldRecord?
    var suggestions: _ViewOutputs?
    var scopes: _ViewOutputs?
    var scopeActivation = SearchScopeActivation.automatic
    var hidden: SearchSuggestionsPlacement.Set = []
    var focus: SearchFieldFocus?
    var selection: Binding<TextSelection?>?
    var presentation = SearchPresentationToolbarBehavior.automatic
    var toolbar = SearchToolbarBehavior.automatic
    var dictation = TextInputDictationBehavior.automatic
}

struct SearchFieldFocus {
    let read: () -> Bool
    let write: (Bool) -> Void
}

enum NavigationSearchKey: PreferenceKey {
    static let defaultValue: [(inout SearchPageSettings) -> Void] = []
    static func reduce(value: inout Value, nextValue: () -> Value) { value += nextValue() }
}

struct NavigationSearchFieldKey: EnvironmentKey {
    static let defaultValue: SearchFieldRecord? = nil
}

private struct SearchActiveKey: EnvironmentKey {
    static let defaultValue = false
}

private struct SearchPlacementKey: EnvironmentKey {
    static let defaultValue = SearchSuggestionsPlacement.automatic
}

private struct SearchTabActivationKey: EnvironmentKey {
    static let defaultValue = TabSearchActivation.automatic
}

extension EnvironmentValues {
    public var isSearching: Bool { return self[SearchActiveKey.self] }
    public var searchSuggestionsPlacement: SearchSuggestionsPlacement { return self[SearchPlacementKey.self] }

    public var dismissSearch: DismissSearchAction {
        let current = self[NavigationSearchFieldKey.self]?.driver
        return onMain { DismissSearchAction(dismiss: { [weak current] in current?.dismiss() }) }
    }
}

private nonisolated struct NavigationSearchModifier: ViewModifier {
    typealias Body = Never
    let request: SearchRequest

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let driver = node.kept["search"] as? NavigationSearchDriver ?? NavigationSearchDriver(node: node)
            node.kept["search"] = driver
            let request = modifier.value.request
            let offered = request.tokens?.offered(inputs.environment) ?? []
            let suggestions = VStack(alignment: .leading, spacing: 4) {
                ForEach(offered, id: \.identity) { token in
                    Button { driver.complete(text: nil, token: token.value) } label: { Text(verbatim: token.label) }
                }
            }
            let tokenViews = make(suggestions, "token suggestions", inputs)
            let field = SearchFieldRecord(request: request, driver: driver, environment: inputs.environment,
                                          suggestions: tokenViews)
            var inner = inputs
            inner.environment[NavigationSearchFieldKey.self] = field
            inner.environment[SearchActiveKey.self] = driver.active
            let content = body(_Graph(), inner)
            let update: (inout SearchPageSettings) -> Void = { $0.field = field }
            return content.telling(NavigationSearchKey.self) { $0 + [Kept(value: [update])] }
        }
    }
}

nonisolated struct SearchSettingsModifier: ViewModifier {
    typealias Body = Never
    let change: (inout SearchPageSettings, _ViewInputs) -> Void

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let made = body(_Graph(), inputs)
        var addition = SearchPageSettings()
        modifier.value.change(&addition, inputs)
        let apply: (inout SearchPageSettings) -> Void = { settings in
            if let suggestions = addition.suggestions { settings.suggestions = suggestions }
            if let scopes = addition.scopes {
                settings.scopes = scopes
                settings.scopeActivation = addition.scopeActivation
            }
            settings.hidden.formUnion(addition.hidden)
            if let focus = addition.focus { settings.focus = focus }
            if let selection = addition.selection { settings.selection = selection }
            if addition.presentation != .automatic { settings.presentation = addition.presentation }
            if addition.toolbar != .automatic { settings.toolbar = addition.toolbar }
            if addition.dictation != .automatic { settings.dictation = addition.dictation }
        }
        return made.telling(NavigationSearchKey.self) { $0 + [Kept(value: [apply])] }
    }
}

extension View {
    nonisolated func searchField(_ request: SearchRequest) -> some View {
        return modifier(NavigationSearchModifier(request: request))
    }

    nonisolated public func searchSuggestions<Suggestions: View>(
        @ViewBuilder _ suggestions: () -> Suggestions
    ) -> some View {
        let choices = suggestions()
        return modifier(SearchSettingsModifier { settings, inputs in
            var inner = inputs
            inner.environment[SearchPlacementKey.self] = .content
            let list = VStack(alignment: .leading, spacing: 0) { choices }
            settings.suggestions = make(list, "suggestions", inner)
        })
    }

    nonisolated public func searchSuggestions(
        _ visibility: Visibility, for placements: SearchSuggestionsPlacement.Set
    ) -> some View {
        return modifier(SearchSettingsModifier { settings, _ in
            if visibility == .hidden { settings.hidden.formUnion(placements) }
        })
    }

    nonisolated public func searchScopes<Value: Hashable, Scopes: View>(
        _ scope: Binding<Value>, activation: SearchScopeActivation, @ViewBuilder _ scopes: () -> Scopes
    ) -> some View {
        let choices = scopes()
        return modifier(SearchSettingsModifier { settings, inputs in
            settings.scopes = make(SearchScopeBar(selection: scope, choices: choices), "scopes", inputs)
            settings.scopeActivation = activation
        })
    }

    nonisolated public func searchScopes<Value: Hashable, Scopes: View>(
        _ scope: Binding<Value>, @ViewBuilder scopes: () -> Scopes
    ) -> some View { return searchScopes(scope, activation: .automatic, scopes) }

    nonisolated public func searchCompletion(_ completion: String) -> some View {
        return SearchCompletionLabel(label: self, completion: completion, token: nil)
    }

    nonisolated public func searchCompletion<Token: Identifiable>(_ token: Token) -> some View {
        return SearchCompletionLabel(label: self, completion: nil, token: token)
    }

    nonisolated public func searchFocused(_ binding: FocusState<Bool>.Binding) -> some View {
        return modifier(SearchSettingsModifier { settings, _ in
            settings.focus = SearchFieldFocus(read: { binding.wrappedValue }, write: { binding.wrappedValue = $0 })
        })
    }

    nonisolated public func searchFocused<Value: Hashable>(
        _ binding: FocusState<Value>.Binding, equals value: Value
    ) -> some View {
        let initialValue = binding.wrappedValue
        return modifier(SearchSettingsModifier { settings, _ in
            settings.focus = SearchFieldFocus(read: { binding.wrappedValue == value }, write: { focused in
                if focused { binding.wrappedValue = value }
                else if binding.wrappedValue == value { binding.wrappedValue = initialValue }
            })
        })
    }

    nonisolated public func searchSelection(_ selection: Binding<TextSelection?>) -> some View {
        return modifier(SearchSettingsModifier { settings, _ in settings.selection = selection })
    }

    nonisolated public func searchPresentationToolbarBehavior(_ behavior: SearchPresentationToolbarBehavior)
        -> some View {
        return modifier(SearchSettingsModifier { settings, _ in settings.presentation = behavior })
    }

    nonisolated public func searchToolbarBehavior(_ behavior: SearchToolbarBehavior) -> some View {
        return modifier(SearchSettingsModifier { settings, _ in settings.toolbar = behavior })
    }

    nonisolated public func searchDictationBehavior(_ dictationBehavior: TextInputDictationBehavior) -> some View {
        return modifier(SearchSettingsModifier { settings, _ in settings.dictation = dictationBehavior })
    }

    nonisolated public func tabViewSearchActivation(_ activation: TabSearchActivation) -> some View {
        return environment(\.[setting: SettingKind<SearchTabActivationKey>()], activation)
    }
}

private nonisolated struct SearchCompletionLabel<Label: View>: View {
    @Environment(\.[setting: SettingKind<NavigationSearchFieldKey>()]) private var field
    let label: Label
    let completion: String?
    let token: Any?

    init(label: Label, completion: String?, token: Any?) {
        self.label = label
        self.completion = completion
        self.token = token
    }

    var body: some View {
        return Button {
            if let field { onMain { field.driver.complete(text: completion, token: token) } }
        } label: { label }
    }
}

public struct SearchUnavailableContent {
    public nonisolated struct Label: View {
        public init() {}
        public var body: some View { return SwiftUI.Label("No Results", systemImage: "magnifyingglass") }
    }

    public nonisolated struct Description: View {
        let text: String?
        public init(text: String? = nil) { self.text = text }
        public var body: some View {
            return Text(text.map { "No results for “\($0)”." } ?? "Try a new search.")
        }
    }

    public nonisolated struct Actions: View {
        public init() {}
        public var body: some View { return EmptyView() }
    }
}
