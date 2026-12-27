// Connects values and presentation bindings to the pages they open.
//
// Used by NavigationStack, NavigationSplitView, and NavigationLink.
// Uses view preferences to find destinations within a page.
//
// Main parts, in order: destination records, presentation records, and view modifiers.

import UIKit

struct NavigationDestination {
    let type: ObjectIdentifier
    let view: (AnyHashable) -> AnyView?
}

public struct _NavigationDestinationCollection {
    var destinations: [NavigationDestination] = []
}

enum NavigationDestinationKey: PreferenceKey {
    static let defaultValue = _NavigationDestinationCollection()

    static func reduce(
        value: inout _NavigationDestinationCollection, nextValue: () -> _NavigationDestinationCollection
    ) {
        value.destinations.append(contentsOf: nextValue().destinations)
    }
}

private nonisolated struct NavigationDestinationModifier: ViewModifier {
    typealias Body = Never
    let destination: NavigationDestination

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = _NavigationDestinationCollection(destinations: [modifier.value.destination])
        return body(_Graph(), inputs).telling(NavigationDestinationKey.self) { $0 + [Kept(value: value)] }
    }
}

struct NavigationPresentation {
    let key: Int
    let identity: AnyHashable?
    let view: AnyView?
    let dismiss: () -> Void
}

enum NavigationPresentationKey: PreferenceKey {
    static let defaultValue: [NavigationPresentation] = []

    static func reduce(value: inout [NavigationPresentation], nextValue: () -> [NavigationPresentation]) {
        value.append(contentsOf: nextValue())
    }
}

nonisolated struct NavigationPresentationModifier: ViewModifier {
    typealias Body = Never
    let presentation: (Int) -> NavigationPresentation

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let node = inputs.node
        let record = node.reading { modifier.value.presentation(node.number) }
        return body(_Graph(), inputs).telling(NavigationPresentationKey.self) { [Kept(value: [record])] + $0 }
    }
}

private struct NavigationStoryboardPage: UIViewControllerRepresentable {
    let name: String
    func makeUIViewController(context: Context) -> UIViewController {
        return UIStoryboard(name: name, bundle: nil).instantiateInitialViewController() ?? UIViewController()
    }
    func updateUIViewController(_ uiViewController: UIViewController, context: Context) {}
}

extension View {
    nonisolated public func navigationDestination<Value: Hashable, Destination: View>(
        for data: Value.Type, @ViewBuilder destination: @escaping (Value) -> Destination
    ) -> some View {
        let record = NavigationDestination(type: ObjectIdentifier(data)) { value in
            guard let matched = value.base as? Value else { return nil }
            return AnyView(destination(matched))
        }
        return modifier(NavigationDestinationModifier(destination: record))
    }

    nonisolated public func navigationDestination<Destination: View>(
        isPresented: Binding<Bool>, @ViewBuilder destination: () -> Destination
    ) -> some View {
        let page = AnyView(destination())
        return modifier(NavigationPresentationModifier { key in
            let active = isPresented.wrappedValue
            return NavigationPresentation(key: key, identity: active ? AnyHashable(true) : nil,
                                          view: active ? page : nil, dismiss: { isPresented.wrappedValue = false })
        })
    }

    nonisolated public func navigationDestination<Value: Hashable, Destination: View>(
        item: Binding<Value?>, @ViewBuilder destination: @escaping (Value) -> Destination
    ) -> some View {
        return modifier(NavigationPresentationModifier { key in
            let selected = item.wrappedValue
            return NavigationPresentation(key: key, identity: selected.map(AnyHashable.init),
                                          view: selected.map { AnyView(destination($0)) },
                                          dismiss: { item.wrappedValue = nil })
        })
    }

    nonisolated public func _navigationDestination<Destination: View>(
        isPresented: Binding<Bool>, @ViewBuilder content: () -> Destination
    ) -> some View {
        return navigationDestination(isPresented: isPresented, destination: content)
    }

    nonisolated public func _navigationDestination<Value: Identifiable, Destination: View>(
        item: Binding<Value?>, @ViewBuilder content: @escaping (Value) -> Destination
    ) -> some View {
        return modifier(NavigationPresentationModifier { key in
            let selected = item.wrappedValue
            return NavigationPresentation(key: key, identity: selected.map { AnyHashable($0.id) },
                                          view: selected.map { AnyView(content($0)) },
                                          dismiss: { item.wrappedValue = nil })
        })
    }

    nonisolated public func _navigationDestination(isPresented: Binding<Bool>, storyboardName: String) -> some View {
        return _navigationDestination(isPresented: isPresented) { NavigationStoryboardPage(name: storyboardName) }
    }

    nonisolated public func _navigationDestination<Value: Identifiable>(
        item: Binding<Value?>, storyboardName: String
    ) -> some View {
        return _navigationDestination(item: item) { _ in NavigationStoryboardPage(name: storyboardName) }
    }
}
