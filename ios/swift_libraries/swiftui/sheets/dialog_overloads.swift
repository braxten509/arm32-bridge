// Adapts titles and bindings to a common dialog request.
//
// Used by alert and confirmation dialog calls with built content.
// Uses the dialog presenter and title localization.
//
// Main parts, in order: title, presentation data, and item overloads.

import Foundation

extension View {
    nonisolated public func alert<A: View>(
        _ title: Text,
        isPresented: Binding<Bool>,
        @ViewBuilder actions: () -> A
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: title, identity: shown ? AnyHashable(true) : nil,
            isSheet: false, actions: shown ? actions() : nil, message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<A: View, M: View>(
        _ title: Text,
        isPresented: Binding<Bool>,
        @ViewBuilder actions: () -> A,
        @ViewBuilder message: () -> M
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: title, identity: shown ? AnyHashable(true) : nil,
            isSheet: false, actions: shown ? actions() : nil, message: shown ? message() : nil,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<A: View>(
        _ titleKey: LocalizedStringKey,
        isPresented: Binding<Bool>,
        @ViewBuilder actions: () -> A
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: Text(titleKey), identity: shown ? AnyHashable(true) : nil,
            isSheet: false, actions: shown ? actions() : nil, message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<A: View, M: View>(
        _ titleKey: LocalizedStringKey,
        isPresented: Binding<Bool>,
        @ViewBuilder actions: () -> A,
        @ViewBuilder message: () -> M
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: Text(titleKey), identity: shown ? AnyHashable(true) : nil,
            isSheet: false, actions: shown ? actions() : nil, message: shown ? message() : nil,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<S: StringProtocol, A: View>(
        _ title: S,
        isPresented: Binding<Bool>,
        @ViewBuilder actions: () -> A
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: Text(verbatim: String(title)), identity: shown ? AnyHashable(true) : nil,
            isSheet: false, actions: shown ? actions() : nil, message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<S: StringProtocol, A: View, M: View>(
        _ title: S,
        isPresented: Binding<Bool>,
        @ViewBuilder actions: () -> A,
        @ViewBuilder message: () -> M
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: Text(verbatim: String(title)), identity: shown ? AnyHashable(true) : nil,
            isSheet: false, actions: shown ? actions() : nil, message: shown ? message() : nil,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<A: View, T>(
        _ title: Text,
        isPresented: Binding<Bool>,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: title, identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<A: View, M: View, T>(
        _ title: Text,
        isPresented: Binding<Bool>,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: title, identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: current.map(message),
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<A: View, T>(
        _ titleKey: LocalizedStringKey,
        isPresented: Binding<Bool>,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: Text(titleKey), identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<A: View, M: View, T>(
        _ titleKey: LocalizedStringKey,
        isPresented: Binding<Bool>,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: Text(titleKey), identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: current.map(message),
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<S: StringProtocol, A: View, T>(
        _ title: S,
        isPresented: Binding<Bool>,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: Text(verbatim: String(title)), identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func alert<S: StringProtocol, A: View, M: View, T>(
        _ title: S,
        isPresented: Binding<Bool>,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: Text(verbatim: String(title)), identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: current.map(message),
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func _alert<A: View, T>(
        _ title: Text,
        item: Binding<T?>,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: title, identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: nil as EmptyView?,
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _alert<A: View, M: View, T>(
        _ title: Text,
        item: Binding<T?>,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: title, identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: current.map(message),
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _alert<A: View, T>(
        _ titleKey: LocalizedStringKey,
        item: Binding<T?>,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: Text(titleKey), identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: nil as EmptyView?,
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _alert<A: View, M: View, T>(
        _ titleKey: LocalizedStringKey,
        item: Binding<T?>,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: Text(titleKey), identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: current.map(message),
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _alert<S: StringProtocol, A: View, T>(
        _ title: S,
        item: Binding<T?>,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: Text(verbatim: String(title)), identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: nil as EmptyView?,
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _alert<S: StringProtocol, A: View, M: View, T>(
        _ title: S,
        item: Binding<T?>,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: Text(verbatim: String(title)), identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: current.map(message),
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _alert<A: View, T>(
        _ title: LocalizedStringResource,
        item: Binding<T?>,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: Text(verbatim: String(localized: title)), identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: nil as EmptyView?,
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _alert<A: View, M: View, T>(
        _ title: LocalizedStringResource,
        item: Binding<T?>,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: Text(verbatim: String(localized: title)), identity: current.map { _ in AnyHashable(true) },
            isSheet: false, actions: current.map(actions), message: current.map(message),
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func confirmationDialog<A: View>(
        _ title: Text,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: () -> A
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? title : nil, identity: shown ? AnyHashable(true) : nil,
            isSheet: true, actions: shown ? actions() : nil, message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func confirmationDialog<A: View, M: View>(
        _ title: Text,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: () -> A,
        @ViewBuilder message: () -> M
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? title : nil, identity: shown ? AnyHashable(true) : nil,
            isSheet: true, actions: shown ? actions() : nil, message: shown ? message() : nil,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func confirmationDialog<A: View>(
        _ titleKey: LocalizedStringKey,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: () -> A
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? Text(titleKey) : nil, identity: shown ? AnyHashable(true) : nil,
            isSheet: true, actions: shown ? actions() : nil, message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func confirmationDialog<A: View, M: View>(
        _ titleKey: LocalizedStringKey,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: () -> A,
        @ViewBuilder message: () -> M
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? Text(titleKey) : nil, identity: shown ? AnyHashable(true) : nil,
            isSheet: true, actions: shown ? actions() : nil, message: shown ? message() : nil,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func confirmationDialog<S: StringProtocol, A: View>(
        _ title: S,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: () -> A
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? Text(verbatim: String(title)) : nil,
            identity: shown ? AnyHashable(true) : nil,
            isSheet: true, actions: shown ? actions() : nil, message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func confirmationDialog<S: StringProtocol, A: View, M: View>(
        _ title: S,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: () -> A,
        @ViewBuilder message: () -> M
    ) -> some View {
        let shown = isPresented.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? Text(verbatim: String(title)) : nil,
            identity: shown ? AnyHashable(true) : nil,
            isSheet: true, actions: shown ? actions() : nil, message: shown ? message() : nil,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func confirmationDialog<A: View, T>(
        _ title: Text,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: titleVisibility == .visible ? title : nil, identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func confirmationDialog<A: View, M: View, T>(
        _ title: Text,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: titleVisibility == .visible ? title : nil, identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: current.map(message),
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func confirmationDialog<A: View, T>(
        _ titleKey: LocalizedStringKey,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: titleVisibility == .visible ? Text(titleKey) : nil, identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func confirmationDialog<A: View, M: View, T>(
        _ titleKey: LocalizedStringKey,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: titleVisibility == .visible ? Text(titleKey) : nil, identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: current.map(message),
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func confirmationDialog<S: StringProtocol, A: View, T>(
        _ title: S,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: titleVisibility == .visible ? Text(verbatim: String(title)) : nil,
            identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: nil as EmptyView?,
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func confirmationDialog<S: StringProtocol, A: View, M: View, T>(
        _ title: S,
        isPresented: Binding<Bool>,
        titleVisibility: Visibility = .automatic,
        presenting data: T?,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = isPresented.wrappedValue ? data : nil
        return presentDialog(
            title: titleVisibility == .visible ? Text(verbatim: String(title)) : nil,
            identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: current.map(message),
            clear: { isPresented.wrappedValue = false })
    }

    nonisolated public func _confirmationDialog<A: View, T>(
        _ title: Text,
        item: Binding<T?>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? title : nil, identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: nil as EmptyView?,
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _confirmationDialog<A: View, M: View, T>(
        _ title: Text,
        item: Binding<T?>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? title : nil, identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: current.map(message),
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _confirmationDialog<A: View, T>(
        _ titleKey: LocalizedStringKey,
        item: Binding<T?>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? Text(titleKey) : nil, identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: nil as EmptyView?,
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _confirmationDialog<A: View, M: View, T>(
        _ titleKey: LocalizedStringKey,
        item: Binding<T?>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? Text(titleKey) : nil, identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: current.map(message),
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _confirmationDialog<S: StringProtocol, A: View, T>(
        _ title: S,
        item: Binding<T?>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? Text(verbatim: String(title)) : nil,
            identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: nil as EmptyView?,
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _confirmationDialog<S: StringProtocol, A: View, M: View, T>(
        _ title: S,
        item: Binding<T?>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? Text(verbatim: String(title)) : nil,
            identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: current.map(message),
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _confirmationDialog<A: View, T>(
        _ title: LocalizedStringResource,
        item: Binding<T?>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? Text(verbatim: String(localized: title)) : nil,
            identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: nil as EmptyView?,
            clear: { item.wrappedValue = nil })
    }

    nonisolated public func _confirmationDialog<A: View, M: View, T>(
        _ title: LocalizedStringResource,
        item: Binding<T?>,
        titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: (T) -> A,
        @ViewBuilder message: (T) -> M
    ) -> some View {
        let current = item.wrappedValue
        return presentDialog(
            title: titleVisibility == .visible ? Text(verbatim: String(localized: title)) : nil,
            identity: current.map { _ in AnyHashable(true) },
            isSheet: true, actions: current.map(actions), message: current.map(message),
            clear: { item.wrappedValue = nil })
    }
}
