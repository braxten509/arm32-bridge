// Shows switches and button toggles backed by one or more values.
//
// Used by Toggle and custom toggle styles.
// Uses UISwitch for switches and Button for button toggles.
//
// Main parts, in order: toggle bindings, style selection, and built-in styles.

import CoreGraphics
import DeveloperToolsSupport
import Foundation
import UIKit

nonisolated public struct Toggle<Label: View>: View {
    let label: Label
    let value: Binding<Bool>
    let mixed: () -> Bool

    nonisolated public init(isOn: Binding<Bool>, @ViewBuilder label: () -> Label) {
        (self.label, value, mixed) = (label(), isOn, { false })
    }

    nonisolated public init<Sources: RandomAccessCollection>(
        sources: Sources, isOn: KeyPath<Sources.Element, Binding<Bool>>, @ViewBuilder label: () -> Label
    ) {
        let bindings = sources.map { $0[keyPath: isOn] }
        self.label = label()
        value = controlBinding(get: { !bindings.isEmpty && bindings.allSatisfy { $0.wrappedValue } },
                               set: { value, transaction in
                                   bindings.forEach { $0.transaction(transaction).wrappedValue = value }
                               })
        mixed = {
            guard let first = bindings.first?.wrappedValue else { return false }
            return bindings.dropFirst().contains { $0.wrappedValue != first }
        }
    }

    nonisolated public var body: some View {
        return StyledToggle(label: label, value: value, mixed: mixed)
    }
}

extension Toggle where Label == ToggleStyleConfiguration.Label {
    nonisolated public init(_ configuration: ToggleStyleConfiguration) {
        (label, value, mixed) = (configuration.label, configuration.$isOn, { configuration.isMixed })
    }
}

extension Toggle where Label == Text {
    nonisolated public init(
        _ title: LocalizedStringKey,
        isOn: Binding<Bool>
    ) {
        self.init(isOn: isOn) { Text(title) }
    }

    nonisolated public init<Sources: RandomAccessCollection>(
        _ title: LocalizedStringKey, sources: Sources,
        isOn: KeyPath<Sources.Element, Binding<Bool>>
    ) {
        self.init(sources: sources, isOn: isOn) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title,
        isOn: Binding<Bool>
    ) {
        self.init(isOn: isOn) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Sources: RandomAccessCollection>(
        _ title: Title, sources: Sources,
        isOn: KeyPath<Sources.Element, Binding<Bool>>
    ) {
        self.init(sources: sources, isOn: isOn) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init(
        _ title: LocalizedStringResource,
        isOn: Binding<Bool>
    ) {
        self.init(isOn: isOn) { Text(verbatim: String(localized: title)) }
    }

    @_disfavoredOverload
    nonisolated public init<Sources: RandomAccessCollection>(
        _ title: LocalizedStringResource, sources: Sources,
        isOn: KeyPath<Sources.Element, Binding<Bool>>
    ) {
        self.init(sources: sources, isOn: isOn) { Text(verbatim: String(localized: title)) }
    }

}

extension Toggle where Label == SwiftUI.Label<Text, Image> {
    nonisolated public init(
        _ title: LocalizedStringKey, systemImage: String,
        isOn: Binding<Bool>
    ) {
        self.init(isOn: isOn) { Label { Text(title) } icon: { Image(systemName: systemImage) } }
    }

    nonisolated public init<Sources: RandomAccessCollection>(
        _ title: LocalizedStringKey, systemImage: String, sources: Sources,
        isOn: KeyPath<Sources.Element, Binding<Bool>>
    ) {
        self.init(sources: sources, isOn: isOn) { Label { Text(title) } icon: { Image(systemName: systemImage) } }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, systemImage: String,
        isOn: Binding<Bool>
    ) {
        self.init(isOn: isOn) { Label { Text(title) } icon: { Image(systemName: systemImage) } }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Sources: RandomAccessCollection>(
        _ title: Title, systemImage: String, sources: Sources,
        isOn: KeyPath<Sources.Element, Binding<Bool>>
    ) {
        self.init(sources: sources, isOn: isOn) { Label { Text(title) } icon: { Image(systemName: systemImage) } }
    }

    @_disfavoredOverload
    nonisolated public init(
        _ title: LocalizedStringResource, systemImage: String,
        isOn: Binding<Bool>
    ) {
        self.init(isOn: isOn) {
            Label { Text(verbatim: String(localized: title)) } icon: { Image(systemName: systemImage) }
        }
    }

    @_disfavoredOverload
    nonisolated public init<Sources: RandomAccessCollection>(
        _ title: LocalizedStringResource, systemImage: String, sources: Sources,
        isOn: KeyPath<Sources.Element, Binding<Bool>>
    ) {
        self.init(sources: sources, isOn: isOn) {
            Label { Text(verbatim: String(localized: title)) } icon: { Image(systemName: systemImage) }
        }
    }

}

extension Toggle where Label == SwiftUI.Label<Text, Image> {
    nonisolated public init(
        _ title: LocalizedStringKey, image: ImageResource,
        isOn: Binding<Bool>
    ) {
        self.init(isOn: isOn) { Label { Text(title) } icon: { Image(image) } }
    }

    nonisolated public init<Sources: RandomAccessCollection>(
        _ title: LocalizedStringKey, image: ImageResource, sources: Sources,
        isOn: KeyPath<Sources.Element, Binding<Bool>>
    ) {
        self.init(sources: sources, isOn: isOn) { Label { Text(title) } icon: { Image(image) } }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, image: ImageResource,
        isOn: Binding<Bool>
    ) {
        self.init(isOn: isOn) { Label { Text(title) } icon: { Image(image) } }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Sources: RandomAccessCollection>(
        _ title: Title, image: ImageResource, sources: Sources,
        isOn: KeyPath<Sources.Element, Binding<Bool>>
    ) {
        self.init(sources: sources, isOn: isOn) { Label { Text(title) } icon: { Image(image) } }
    }

    @_disfavoredOverload
    nonisolated public init(
        _ title: LocalizedStringResource, image: ImageResource,
        isOn: Binding<Bool>
    ) {
        self.init(isOn: isOn) { Label { Text(verbatim: String(localized: title)) } icon: { Image(image) } }
    }

    @_disfavoredOverload
    nonisolated public init<Sources: RandomAccessCollection>(
        _ title: LocalizedStringResource, image: ImageResource, sources: Sources,
        isOn: KeyPath<Sources.Element, Binding<Bool>>
    ) {
        self.init(sources: sources, isOn: isOn) {
            Label { Text(verbatim: String(localized: title)) } icon: { Image(image) }
        }
    }

}

@preconcurrency @MainActor public protocol ToggleStyle {
    associatedtype Body: View
    typealias Configuration = ToggleStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

public struct ToggleStyleConfiguration {
    @MainActor @preconcurrency public struct Label: View {
        let content: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "toggle label", inputs) }
        }
    }

    public let label: Label
    @Binding public var isOn: Bool
    public var isMixed: Bool
}

private struct ToggleStyleSetting: EnvironmentKey {
    static let defaultValue: (@MainActor (ToggleStyleConfiguration) -> AnyView)? = nil
}

private extension EnvironmentValues {
    var installedToggleStyle: (@MainActor (ToggleStyleConfiguration) -> AnyView)? {
        get { self[ToggleStyleSetting.self] }
        set { self[ToggleStyleSetting.self] = newValue }
    }
}

extension View {
    nonisolated public func toggleStyle<Style: ToggleStyle>(_ style: Style) -> some View {
        return environment(\.installedToggleStyle, { AnyView(style.makeBody(configuration: $0)) })
    }
}

private struct StyledToggle<Label: View>: View {
    let label: Label
    let value: Binding<Bool>
    let mixed: () -> Bool

    @Environment(\.installedToggleStyle) private var style

    var body: some View {
        let configuration = ToggleStyleConfiguration(label: .init(content: AnyView(label)),
                                                      isOn: value, isMixed: mixed())
        if let style {
            style(configuration).environment(\.installedToggleStyle, nil)
        } else {
            SwitchToggleStyle().makeBody(configuration: configuration)
        }
    }
}

nonisolated public struct DefaultToggleStyle: ToggleStyle {
    nonisolated public init() {}

    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return SwitchToggleStyle().makeBody(configuration: configuration)
    }
}

nonisolated public struct SwitchToggleStyle: ToggleStyle {
    private let tint: Color?
    nonisolated public init() { tint = nil }
    nonisolated public init(tint: Color) { self.tint = tint }

    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return SwitchRow(configuration: configuration, tint: tint)
    }
}

nonisolated public struct ButtonToggleStyle: ToggleStyle {
    nonisolated public init() {}

    @ViewBuilder nonisolated public func makeBody(configuration: Configuration) -> some View {
        let button = Button {
            configuration.isOn = !configuration.isOn
        } label: {
            configuration.label
        }
        if configuration.isOn {
            button.buttonStyle(BorderedProminentButtonStyle())
        } else {
            button.buttonStyle(BorderedButtonStyle())
        }
    }
}

extension ToggleStyle where Self == DefaultToggleStyle {
    nonisolated public static var automatic: Self { return Self() }
}

extension ToggleStyle where Self == SwitchToggleStyle {
    nonisolated public static var `switch`: Self { return Self() }
}

extension ToggleStyle where Self == ButtonToggleStyle {
    nonisolated public static var button: Self { return Self() }
}

private struct SwitchRow: View {
    let configuration: ToggleStyleConfiguration
    let tint: Color?
    @Environment(\.controlLabelsHidden) private var hidesLabel

    var body: some View {
        HStack {
            if !hidesLabel {
                configuration.label
                Spacer(minLength: 8)
            }
            NativeToggle(value: configuration.$isOn, mixed: configuration.isMixed, tint: tint)
        }
    }
}

private struct NativeToggle: View {
    let value: Binding<Bool>
    let mixed: Bool
    let tint: Color?
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let toggle = view.value
            let node = inputs.node
            let control = node.kept["switch"] as? UISwitch ?? UISwitch(frame: .zero)
            node.kept["switch"] = control
            let selected = node.reading { toggle.value.wrappedValue }
            if selected != control.isOn { control.setOn(selected, animated: inputs.transaction.animation != nil) }
            control.isEnabled = inputs.environment.isEnabled
            control.onTintColor = toggle.tint?.resolve(in: inputs.environment).uiColor ?? inputs.environment.controlTint
            control.accessibilityValue = toggle.mixed ? NSLocalizedString("Mixed", comment: "") : nil
            ControlEvents.attach(to: control, in: node).change = { [weak control] _ in
                guard let control else { return }
                toggle.value.wrappedValue = control.isOn
            }
            return _ViewOutputs(items: { [Item.showing(control, inputs) { _ in control.intrinsicContentSize }] })
        }
    }
}
