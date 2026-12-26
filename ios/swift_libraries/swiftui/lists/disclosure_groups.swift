// Shows a label that opens or closes more views below it.
//
// Used by outline rows and programs with disclosure groups.
// Uses bindings so a style and the program can share the open state.
//
// Main parts, in order: style values, the group, and the automatic style.

import Foundation

@MainActor @preconcurrency
public protocol DisclosureGroupStyle {
    associatedtype Body: View
    typealias Configuration = DisclosureGroupStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

public struct DisclosureGroupStyleConfiguration {
    public struct Label: View {
        let view: AnyView
        public typealias Body = Never

        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return make(view.value.view, "label", inputs)
        }
    }

    public struct Content: View {
        let view: () -> AnyView
        public typealias Body = Never

        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return make(inputs.node.reading(view.value.view), "content", inputs)
        }
    }

    public let label: Label
    public let content: Content
    @Binding public var isExpanded: Bool
}

private struct DisclosureStyleKey: EnvironmentKey {
    static let defaultValue: any DisclosureGroupStyle = AutomaticDisclosureGroupStyle()
}

extension View {
    nonisolated public func disclosureGroupStyle<Style: DisclosureGroupStyle>(_ style: Style) -> some View {
        return environment(\.[setting: SettingKind<DisclosureStyleKey>()], style as any DisclosureGroupStyle)
    }
}

nonisolated public struct DisclosureGroup<Label: View, Content: View>: View {
    let label: Label
    let content: () -> Content
    let isExpanded: Binding<Bool>?

    public init(@ViewBuilder content: @escaping () -> Content, @ViewBuilder label: () -> Label) {
        self.label = label()
        self.content = content
        self.isExpanded = nil
    }

    public init(
        isExpanded: Binding<Bool>, @ViewBuilder content: @escaping () -> Content, @ViewBuilder label: () -> Label
    ) {
        self.label = label()
        self.content = content
        self.isExpanded = isExpanded
    }

    public var body: some View {
        DisclosureBody(label: AnyView(label), content: { AnyView(content()) }, expanded: isExpanded)
    }
}

extension DisclosureGroup where Label == Text {
    nonisolated public init(_ titleKey: LocalizedStringKey, @ViewBuilder content: @escaping () -> Content) {
        self.init(content: content) { Text(titleKey) }
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey, isExpanded: Binding<Bool>, @ViewBuilder content: @escaping () -> Content
    ) {
        self.init(isExpanded: isExpanded, content: content) { Text(titleKey) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(_ label: Title, @ViewBuilder content: @escaping () -> Content) {
        self.init(content: content) { Text(label) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ label: Title, isExpanded: Binding<Bool>, @ViewBuilder content: @escaping () -> Content
    ) {
        self.init(isExpanded: isExpanded, content: content) { Text(label) }
    }
}

private nonisolated struct DisclosureBody: View {
    let label: AnyView
    let content: () -> AnyView
    let expanded: Binding<Bool>?
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let state = inputs.node.kept["expanded"] as? KeptValue<Bool> ?? KeptValue(false)
        inputs.node.kept["expanded"] = state
        let group = view.value
        let configuration = DisclosureGroupStyleConfiguration(
            label: .init(view: group.label), content: .init(view: group.content),
            isExpanded: group.expanded ?? Binding(location: state, value: state.read()))
        return onMain {
            let style = inputs.environment[DisclosureStyleKey.self]
            return showDisclosure(style, configuration, inputs)
        }
    }
}

@MainActor
private func showDisclosure<Style: DisclosureGroupStyle>(
    _ style: Style, _ configuration: DisclosureGroupStyleConfiguration, _ inputs: _ViewInputs
) -> _ViewOutputs {
    return make(inputs.node.reading { style.makeBody(configuration: configuration) }, "style", inputs)
}

nonisolated public struct AutomaticDisclosureGroupStyle: DisclosureGroupStyle {
    public init() {}

    @MainActor public func makeBody(configuration: Configuration) -> some View {
        AutomaticDisclosureBody(configuration: configuration)
    }
}

extension DisclosureGroupStyle where Self == AutomaticDisclosureGroupStyle {
    nonisolated public static var automatic: AutomaticDisclosureGroupStyle { .init() }
}

private struct AutomaticDisclosureBody: View {
    let configuration: DisclosureGroupStyleConfiguration

    @ViewBuilder var body: some View {
        Button(action: { withAnimation { configuration.isExpanded.toggle() } }) {
            HStack {
                configuration.label
                Spacer()
                _DisclosureIndicator(isExpanded: configuration.isExpanded)
            }
        }
        .buttonStyle(.plain)
        if configuration.isExpanded { configuration.content.padding(.leading, 16) }
    }
}

nonisolated public struct _DisclosureIndicator: View {
    let isExpanded: Bool

    public init() { self.init(isExpanded: false) }

    init(isExpanded: Bool) { self.isExpanded = isExpanded }

    nonisolated public var body: some View {
        Image(systemName: isExpanded ? "chevron.down" : "chevron.right")
            .font(.footnote.weight(.semibold))
            .foregroundStyle(Color.secondary)
    }
}

nonisolated public struct OutlineSubgroupChildren: View {
    let view: AnyView
    public typealias Body = Never

    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return make(view.value.view, "children", inputs)
    }
}
