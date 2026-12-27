// Opens a page when a link is pressed or its selection changes.
//
// Used by lists, split columns, and navigation stacks.
// Uses Button for touch and the stack for both kinds of link.
//
// Main parts, in order: value links, page links, and the label shown on screen.

import UIKit

nonisolated public struct NavigationLink<Label: View, Destination: View>: View {
    private let label: Label
    private let value: NavigationValue?
    private let destination: Destination?
    private let active: Binding<Bool>?

    private init(label: Label, value: NavigationValue?, destination: Destination?, active: Binding<Bool>?) {
        self.label = label
        self.value = value
        self.destination = destination
        self.active = active
    }

    public init(destination: Destination, @ViewBuilder label: () -> Label) {
        self.init(label: label(), value: nil, destination: destination, active: nil)
    }

    public init(@ViewBuilder destination: () -> Destination, @ViewBuilder label: () -> Label) {
        self.init(destination: destination(), label: label)
    }

    public init(destination: Destination, isActive: Binding<Bool>, @ViewBuilder label: () -> Label) {
        self.init(label: label(), value: nil, destination: destination, active: isActive)
    }

    public init(isActive: Binding<Bool>, @ViewBuilder destination: () -> Destination, @ViewBuilder label: () -> Label) {
        self.init(destination: destination(), isActive: isActive, label: label)
    }

    public init<Value: Hashable>(
        destination: Destination, tag: Value, selection: Binding<Value?>, @ViewBuilder label: () -> Label
    ) {
        let active = Binding(get: { selection.wrappedValue == tag }, set: { active in
            if active { selection.wrappedValue = tag }
            else if selection.wrappedValue == tag { selection.wrappedValue = nil }
        })
        self.init(destination: destination, isActive: active, label: label)
    }

    public init<Value: Hashable>(
        tag: Value, selection: Binding<Value?>, @ViewBuilder destination: () -> Destination,
        @ViewBuilder label: () -> Label
    ) {
        self.init(destination: destination(), tag: tag, selection: selection, label: label)
    }

    public var body: some View {
        return NavigationLinkLabel(
            label: label, value: value, destination: destination.map(AnyView.init), active: active
        )
    }

    public func isDetailLink(_ isDetailLink: Bool) -> some View {
        return environment(\.[setting: SettingKind<NavigationDetailLinkKey>()], isDetailLink)
    }
}

extension NavigationLink where Destination == Never {
    nonisolated public init<Value: Hashable>(value: Value?, @ViewBuilder label: () -> Label) {
        self.init(label: label(), value: value.map(NavigationValue.init), destination: nil, active: nil)
    }

    nonisolated public init<Value: Hashable & Codable>(value: Value?, @ViewBuilder label: () -> Label) {
        self.init(label: label(), value: value.map(NavigationValue.init), destination: nil, active: nil)
    }
}

extension NavigationLink where Label == Text {
    nonisolated public init(_ titleKey: LocalizedStringKey, destination: Destination) {
        self.init(destination: destination) { Text(titleKey) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(_ title: Title, destination: Destination) {
        self.init(destination: destination) { Text(title) }
    }

    nonisolated public init(_ titleKey: LocalizedStringKey, destination: Destination, isActive: Binding<Bool>) {
        self.init(destination: destination, isActive: isActive) { Text(titleKey) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(_ title: Title, destination: Destination, isActive: Binding<Bool>) {
        self.init(destination: destination, isActive: isActive) { Text(title) }
    }

    nonisolated public init<Value: Hashable>(
        _ titleKey: LocalizedStringKey, destination: Destination, tag: Value, selection: Binding<Value?>
    ) {
        self.init(destination: destination, tag: tag, selection: selection) { Text(titleKey) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Value: Hashable>(
        _ title: Title, destination: Destination, tag: Value, selection: Binding<Value?>
    ) {
        self.init(destination: destination, tag: tag, selection: selection) { Text(title) }
    }
}

extension NavigationLink where Label == Text, Destination == Never {
    nonisolated public init<Value: Hashable>(_ titleKey: LocalizedStringKey, value: Value?) {
        self.init(value: value) { Text(titleKey) }
    }

    nonisolated public init<Value: Hashable & Codable>(_ titleKey: LocalizedStringKey, value: Value?) {
        self.init(value: value) { Text(titleKey) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Value: Hashable>(_ title: Title, value: Value?) {
        self.init(value: value) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Value: Hashable & Codable>(_ title: Title, value: Value?) {
        self.init(value: value) { Text(title) }
    }
}

private struct NavigationDetailLinkKey: EnvironmentKey {
    static let defaultValue = true
}

private nonisolated struct NavigationLinkLabel<Label: View>: View {
    typealias Body = Never
    let label: Label
    let value: NavigationValue?
    let destination: AnyView?
    let active: Binding<Bool>?

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let link = view.value
            let context = inputs.environment[NavigationPageKey.self]
            let coordinator = context?.stack
            let page = context?.page
            let key = inputs.node.number
            let detail = inputs.environment[NavigationDetailLinkKey.self]
            let inList = inputs.node.isInNavigationList
            let enabled = coordinator != nil && (link.destination != nil || link.value != nil)
            let button = Button {
                if let active = link.active {
                    active.wrappedValue = true
                } else if let value = link.value {
                    coordinator?.open(value, from: page)
                } else if let destination = link.destination {
                    coordinator?.open(destination, key: key, from: page, detail: detail)
                }
            } label: {
                if inList {
                    HStack(spacing: 8) {
                        link.label
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.forward")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundColor(.secondary)
                            .accessibilityHidden(true)
                    }
                } else {
                    link.label
                }
            }
            .disabled(!enabled)
            let made = make(button, "label", inputs)
            guard let active = link.active, let destination = link.destination else { return made }
            let isActive = inputs.node.reading { active.wrappedValue }
            let record = NavigationPresentation(key: key, identity: isActive ? AnyHashable(true) : nil,
                                                view: isActive ? destination : nil,
                                                dismiss: { active.wrappedValue = false })
            return made.telling(NavigationPresentationKey.self) { [Kept(value: [record])] + $0 }
        }
    }
}
