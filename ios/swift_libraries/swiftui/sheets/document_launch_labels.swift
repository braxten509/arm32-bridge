// Lets document launch content supply a title and a subtitle.
//
// Used by the document launch screen and its action views.
// Uses text preferences in the launch view tree.
//
// Main parts, in order: preference keys and text overloads.

import Foundation

struct LaunchTitleKey: PreferenceKey {
    static let defaultValue: Text? = nil
    static func reduce(value: inout Text?, nextValue: () -> Text?) { value = value ?? nextValue() }
}

struct LaunchSubtitleKey: PreferenceKey {
    static let defaultValue: Text? = nil
    static func reduce(value: inout Text?, nextValue: () -> Text?) { value = value ?? nextValue() }
}

extension View {
    nonisolated public func documentLaunchTitle(_ text: Text) -> some View {
        return preference(key: LaunchTitleKey.self, value: text)
    }

    nonisolated public func documentLaunchTitle(_ key: LocalizedStringKey) -> some View {
        return documentLaunchTitle(Text(key))
    }

    @_disfavoredOverload
    nonisolated public func documentLaunchTitle(_ resource: LocalizedStringResource) -> some View {
        return documentLaunchTitle(Text(resource))
    }

    @_disfavoredOverload
    nonisolated public func documentLaunchTitle<Label: StringProtocol>(_ text: Label) -> some View {
        return documentLaunchTitle(Text(verbatim: String(text)))
    }

    nonisolated public func documentLaunchSubtitle(_ text: Text) -> some View {
        return preference(key: LaunchSubtitleKey.self, value: text)
    }

    nonisolated public func documentLaunchSubtitle(_ key: LocalizedStringKey) -> some View {
        return documentLaunchSubtitle(Text(key))
    }

    @_disfavoredOverload
    nonisolated public func documentLaunchSubtitle(_ resource: LocalizedStringResource) -> some View {
        return documentLaunchSubtitle(Text(resource))
    }

    @_disfavoredOverload
    nonisolated public func documentLaunchSubtitle<Label: StringProtocol>(_ text: Label) -> some View {
        return documentLaunchSubtitle(Text(verbatim: String(text)))
    }
}
