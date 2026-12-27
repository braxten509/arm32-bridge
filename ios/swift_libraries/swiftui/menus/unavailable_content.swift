// Gives an empty screen a title, explanation, and optional actions.
//
// Used by unavailable content and no-results views.
// Uses the search field's binding when the app supplies no search text.
//
// Main parts, in order: empty content, image titles, and search text.

import UIKit

nonisolated public struct ContentUnavailableView<Label: View, Description: View, Actions: View>: View {
    private let label: Label
    private let description: Description
    private let actions: Actions

    public init(
        @ViewBuilder label: () -> Label, @ViewBuilder description: () -> Description = { EmptyView() },
        @ViewBuilder actions: () -> Actions = { EmptyView() }
    ) {
        (self.label, self.description, self.actions) = (label(), description(), actions())
    }

    public var body: some View {
        return VStack(spacing: 10) {
            label.labelStyle(UnavailableLabelStyle())
            description.font(.subheadline).foregroundStyle(.secondary)
            actions
        }
        .multilineTextAlignment(.center)
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

private nonisolated struct UnavailableLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        return VStack(spacing: 12) {
            configuration.icon.font(.system(size: 42)).foregroundStyle(.secondary)
            configuration.title.font(.title2.weight(.semibold))
        }
    }
}

extension ContentUnavailableView where Label == SwiftUI.Label<Text, Image>, Description == Text?, Actions == EmptyView {
    public init(_ title: LocalizedStringKey, image name: String, description: Text? = nil) {
        self.init(label: { Label(title, image: name) }, description: { description })
    }

    public init(_ title: LocalizedStringKey, systemImage name: String, description: Text? = nil) {
        self.init(label: { Label(title, systemImage: name) }, description: { description })
    }

    @_disfavoredOverload public init<Title: StringProtocol>(
        _ title: Title, image name: String, description: Text? = nil
    ) {
        self.init(label: { Label(title, image: name) }, description: { description })
    }

    @_disfavoredOverload public init<Title: StringProtocol>(
        _ title: Title, systemImage name: String, description: Text? = nil
    ) {
        self.init(label: { Label(title, systemImage: name) }, description: { description })
    }
}

public struct SearchUnavailableContent {
    nonisolated public struct Label: View {
        public var body: some View { return SwiftUI.Label("No Results", systemImage: "magnifyingglass") }
    }

    nonisolated public struct Description: View {
        let searchText: String?
        @Environment(\.[setting: SettingKind<NavigationSearchFieldKey>()]) private var field

        public var body: some View {
            let query = searchText ?? field?.request.text.wrappedValue ?? ""
            if query.isEmpty {
                Text("Try a different search.")
            } else {
                Text("No results for “\(query)”. Try a different search.")
            }
        }
    }

    nonisolated public struct Actions: View {
        public var body: some View { return EmptyView() }
    }
}

extension ContentUnavailableView
where Label == SearchUnavailableContent.Label, Description == SearchUnavailableContent.Description,
      Actions == SearchUnavailableContent.Actions {
    public static var search: ContentUnavailableView<Label, Description, Actions> { return makeSearch(nil) }

    public static func search(text: String) -> ContentUnavailableView<Label, Description, Actions> {
        return makeSearch(text)
    }

    private static func makeSearch(_ text: String?) -> ContentUnavailableView<Label, Description, Actions> {
        return Self(
            label: { Label() }, description: { Description(searchText: text) }, actions: { Actions() })
    }
}
