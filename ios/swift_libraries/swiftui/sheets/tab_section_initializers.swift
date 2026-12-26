// Creates tab sections from titles and custom headers.
//
// Used by tab content builders in an app.
// Uses the tab values that the container reads.
//
// Main parts, in order: labeled and custom content initializers.

import Foundation

extension TabSection where Content: TabContent, SelectionValue: Hashable {
    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        @TabContentBuilder<SelectionValue> content: () -> Content
    )
        where Header == Text, Footer == EmptyView
    {
        self.init(header: Text(titleKey), content: content(), footer: EmptyView())
    }

    nonisolated public init<S>(
        _ title: S,
        @TabContentBuilder<SelectionValue> content: () -> Content
    )
        where Header == Text, Footer == EmptyView, S : StringProtocol
    {
        self.init(header: Text(verbatim: String(title)), content: content(), footer: EmptyView())
    }

    nonisolated public init<V, S>(
        _ title: S,
        @TabContentBuilder<V?> content: () -> Content
    )
        where Header == Text, Footer == EmptyView, SelectionValue == V?, V : Hashable, S : StringProtocol
    {
        self.init(header: Text(verbatim: String(title)), content: content(), footer: EmptyView())
    }

    nonisolated public init<V>(
        _ titleKey: LocalizedStringKey,
        @TabContentBuilder<V?> content: () -> Content
    )
        where Header == Text, Footer == EmptyView, SelectionValue == V?, V : Hashable
    {
        self.init(header: Text(titleKey), content: content(), footer: EmptyView())
    }

    nonisolated public init<V, S>(
        _ title: S,
        @TabContentBuilder<V?> liftedContent content: () -> Content
    )
        where Header == Text, Footer == EmptyView, SelectionValue == V?, V : Hashable, S : StringProtocol
    {
        self.init(header: Text(verbatim: String(title)), content: content(), footer: EmptyView())
    }

    nonisolated public init<V>(
        _ titleKey: LocalizedStringKey,
        @TabContentBuilder<V?> liftedContent content: () -> Content
    )
        where Header == Text, Footer == EmptyView, SelectionValue == V?, V : Hashable
    {
        self.init(header: Text(titleKey), content: content(), footer: EmptyView())
    }

    nonisolated public init(
        @TabContentBuilder<SelectionValue> content: () -> Content
    )
        where Header == EmptyView, Footer == EmptyView
    {
        self.init(header: EmptyView(), content: content(), footer: EmptyView())
    }

    nonisolated public init<V>(
        @TabContentBuilder<V?> content: () -> Content
    )
        where Header == EmptyView, Footer == EmptyView, SelectionValue == V?, V : Hashable
    {
        self.init(header: EmptyView(), content: content(), footer: EmptyView())
    }

    nonisolated public init(
        @TabContentBuilder<SelectionValue> content: () -> Content,
        @ViewBuilder header: () -> Header
    )
        where Header : View, Footer == EmptyView
    {
        self.init(header: header(), content: content(), footer: EmptyView())
    }

    nonisolated public init<V>(
        @TabContentBuilder<V?> content: () -> Content,
        @ViewBuilder header: () -> Header
    )
        where Header : View, Footer == EmptyView, SelectionValue == V?, V : Hashable
    {
        self.init(header: header(), content: content(), footer: EmptyView())
    }

    nonisolated public init<V>(
        @TabContentBuilder<V?> liftedContent content: () -> Content
    )
        where Header == EmptyView, Footer == EmptyView, SelectionValue == V?, V : Hashable
    {
        self.init(header: EmptyView(), content: content(), footer: EmptyView())
    }

    nonisolated public init<V>(
        @TabContentBuilder<V?> liftedContent content: () -> Content,
        @ViewBuilder header: () -> Header
    )
        where Header : View, Footer == EmptyView, SelectionValue == V?, V : Hashable
    {
        self.init(header: header(), content: content(), footer: EmptyView())
    }
}
