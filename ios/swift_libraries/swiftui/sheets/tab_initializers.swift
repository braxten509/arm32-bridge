// Creates tabs from titles, images, and custom labels.
//
// Used by tab content builders in an app.
// Uses the tab values that the container reads.
//
// Main parts, in order: labeled and custom content initializers.

import Foundation

extension Tab where Value: Hashable, Content: View, Label: View {
    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        image: String,
        value: Value,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(image)), role: nil)
    }

    nonisolated public init<S, T>(
        _ title: S,
        image: String,
        value: T,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, S : StringProtocol, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(image)), role: nil)
    }

    nonisolated public init<S>(
        _ title: S,
        image: String,
        value: Value,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel, S : StringProtocol
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(image)), role: nil)
    }

    nonisolated public init<T>(
        _ titleKey: LocalizedStringKey,
        image: String,
        value: T,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(image)), role: nil)
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        image: String,
        value: Value,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(localized: titleResource)), image: Image(image)),
            role: nil
        )
    }

    nonisolated public init<T>(
        _ titleResource: LocalizedStringResource,
        image: String,
        value: T,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(localized: titleResource)), image: Image(image)),
            role: nil
        )
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        image: String,
        value: Value,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(image)), role: role)
    }

    nonisolated public init<S, T>(
        _ title: S,
        image: String,
        value: T,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, S : StringProtocol, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(image)), role: role)
    }

    nonisolated public init<S>(
        _ title: S,
        image: String,
        value: Value,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel, S : StringProtocol
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(image)), role: role)
    }

    nonisolated public init<T>(
        _ titleKey: LocalizedStringKey,
        image: String,
        value: T,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(image)), role: role)
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        image: String,
        value: Value,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(localized: titleResource)), image: Image(image)),
            role: role
        )
    }

    nonisolated public init<T>(
        _ titleResource: LocalizedStringResource,
        image: String,
        value: T,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(localized: titleResource)), image: Image(image)),
            role: role
        )
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        systemImage: String,
        value: Value,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(systemName: systemImage)), role: nil)
    }

    nonisolated public init<S, T>(
        _ title: S,
        systemImage: String,
        value: T,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, S : StringProtocol, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(systemName: systemImage)),
            role: nil
        )
    }

    nonisolated public init<S>(
        _ title: S,
        systemImage: String,
        value: Value,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel, S : StringProtocol
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(systemName: systemImage)),
            role: nil
        )
    }

    nonisolated public init<T>(
        _ titleKey: LocalizedStringKey,
        systemImage: String,
        value: T,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(systemName: systemImage)), role: nil)
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        systemImage: String,
        value: Value,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(
                title: Text(verbatim: String(localized: titleResource)), image: Image(systemName: systemImage)
            ),
            role: nil
        )
    }

    nonisolated public init<T>(
        _ titleResource: LocalizedStringResource,
        systemImage: String,
        value: T,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(
                title: Text(verbatim: String(localized: titleResource)), image: Image(systemName: systemImage)
            ),
            role: nil
        )
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        systemImage: String,
        value: Value,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(systemName: systemImage)), role: role)
    }

    nonisolated public init<S, T>(
        _ title: S,
        systemImage: String,
        value: T,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, S : StringProtocol, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(systemName: systemImage)),
            role: role
        )
    }

    nonisolated public init<S>(
        _ title: S,
        systemImage: String,
        value: Value,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel, S : StringProtocol
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(systemName: systemImage)),
            role: role
        )
    }

    nonisolated public init<T>(
        _ titleKey: LocalizedStringKey,
        systemImage: String,
        value: T,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(systemName: systemImage)), role: role)
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        systemImage: String,
        value: Value,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(
                title: Text(verbatim: String(localized: titleResource)), image: Image(systemName: systemImage)
            ),
            role: role
        )
    }

    nonisolated public init<T>(
        _ titleResource: LocalizedStringResource,
        systemImage: String,
        value: T,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Value == T?, Label == DefaultTabLabel, T : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(
                title: Text(verbatim: String(localized: titleResource)), image: Image(systemName: systemImage)
            ),
            role: role
        )
    }

    nonisolated public init(
        value: Value,
        @ViewBuilder content: () -> Content
    )
        where Label == EmptyView
    {
        self.init(tabValue: .some(value), content: content(), label: EmptyView(), role: nil)
    }

    nonisolated public init<V>(
        value: V,
        @ViewBuilder content: () -> Content
    )
        where Value == V?, Label == EmptyView, V : Hashable
    {
        self.init(tabValue: .some(.some(value)), content: content(), label: EmptyView(), role: nil)
    }

    nonisolated public init(
        value: Value,
        @ViewBuilder content: () -> Content,
        @ViewBuilder label: () -> Label
    )
    {
        self.init(tabValue: .some(value), content: content(), label: label(), role: nil)
    }

    nonisolated public init<V>(
        value: V,
        @ViewBuilder content: () -> Content,
        @ViewBuilder label: () -> Label
    )
        where Value == V?, V : Hashable
    {
        self.init(tabValue: .some(.some(value)), content: content(), label: label(), role: nil)
    }

    nonisolated public init(
        value: Value,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: .some(value), content: content(),
            label: DefaultTabLabel(title: nil, image: nil), role: role)
    }

    nonisolated public init<V>(
        value: V,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Value == V?, Label == DefaultTabLabel, V : Hashable
    {
        self.init(
            tabValue: .some(.some(value)), content: content(),
            label: DefaultTabLabel(title: nil, image: nil), role: role)
    }

    nonisolated public init(
        value: Value,
        role: TabRole?,
        @ViewBuilder content: () -> Content,
        @ViewBuilder label: () -> Label
    )
    {
        self.init(tabValue: .some(value), content: content(), label: label(), role: role)
    }

    nonisolated public init<V>(
        value: V,
        role: TabRole?,
        @ViewBuilder content: () -> Content,
        @ViewBuilder label: () -> Label
    )
        where Value == V?, V : Hashable
    {
        self.init(tabValue: .some(.some(value)), content: content(), label: label(), role: role)
    }
}

extension Tab where Value == Never, Content: View, Label: View {
    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        image: String,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(image)), role: nil)
    }

    nonisolated public init<S>(
        _ title: S,
        image: String,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel, S : StringProtocol
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(image)), role: nil)
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        image: String,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(localized: titleResource)), image: Image(image)),
            role: nil
        )
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        image: String,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(image)), role: role)
    }

    nonisolated public init<S>(
        _ title: S,
        image: String,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel, S : StringProtocol
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(image)), role: role)
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        image: String,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(localized: titleResource)), image: Image(image)),
            role: role
        )
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        systemImage: String,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(systemName: systemImage)), role: nil)
    }

    nonisolated public init<S>(
        _ title: S,
        systemImage: String,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel, S : StringProtocol
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(systemName: systemImage)),
            role: nil
        )
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        systemImage: String,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(
                title: Text(verbatim: String(localized: titleResource)), image: Image(systemName: systemImage)
            ),
            role: nil
        )
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        systemImage: String,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(title: Text(titleKey), image: Image(systemName: systemImage)), role: role)
    }

    nonisolated public init<S>(
        _ title: S,
        systemImage: String,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel, S : StringProtocol
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(title: Text(verbatim: String(title)), image: Image(systemName: systemImage)),
            role: role
        )
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        systemImage: String,
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(
            tabValue: nil, content: content(),
            label: DefaultTabLabel(
                title: Text(verbatim: String(localized: titleResource)), image: Image(systemName: systemImage)
            ),
            role: role
        )
    }

    nonisolated public init(
        @ViewBuilder content: () -> Content
    )
        where Label == EmptyView
    {
        self.init(tabValue: nil, content: content(), label: EmptyView(), role: nil)
    }

    nonisolated public init(
        @ViewBuilder content: () -> Content,
        @ViewBuilder label: () -> Label
    )
    {
        self.init(tabValue: nil, content: content(), label: label(), role: nil)
    }

    nonisolated public init(
        role: TabRole?,
        @ViewBuilder content: () -> Content
    )
        where Label == DefaultTabLabel
    {
        self.init(tabValue: nil, content: content(), label: DefaultTabLabel(title: nil, image: nil), role: role)
    }

    nonisolated public init(
        role: TabRole?,
        @ViewBuilder content: () -> Content,
        @ViewBuilder label: () -> Label
    )
    {
        self.init(tabValue: nil, content: content(), label: label(), role: role)
    }
}
