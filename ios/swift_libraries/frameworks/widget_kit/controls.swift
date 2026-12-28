// Controls for Control Center and the lock screen: their configurations, buttons and toggles.
//
// Used by widget extensions that declare controls; the app's side lists them as records.
// Uses SwiftUI's control widget types, the intents and `configurations.swift`'s record.
//
// Main parts, in order: value providers, the two configurations, their modifiers, and the button and toggle.

import AppIntents
import Foundation
import SwiftUI

public protocol ControlValueProvider {
    associatedtype Value

    var previewValue: Value { get }

    func currentValue() async throws -> Value
}

public protocol AppIntentControlValueProvider {
    associatedtype Value
    associatedtype Configuration: ControlConfigurationIntent

    func previewValue(configuration: Configuration) -> Value
    func currentValue(configuration: Configuration) async throws -> Value
}

/// A control's configuration that is only its record.
struct RecordedControlConfiguration: ControlWidgetConfiguration {
    typealias Body = Never

    let record: @MainActor () -> WidgetRecord

    static func _makeWidgetControlConfiguration(
        control: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        _WidgetOutputs(_gamebridgeConfigurations: [control._gamebridgeValue.record()])
    }
}

struct ChangedControlConfiguration<Content: ControlWidgetConfiguration>: ControlWidgetConfiguration {
    typealias Body = Never

    let content: Content
    let change: @MainActor (WidgetRecord) -> Void

    static func _makeWidgetControlConfiguration(
        control: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        let value = control._gamebridgeValue
        let made = Content._makeWidgetControlConfiguration(control: control[\.content], inputs: inputs)
        for case let record as WidgetRecord in made._gamebridgeConfigurations { value.change(record) }
        return made
    }
}

@MainActor private func controlRecord(_ kind: String) -> some ControlWidgetConfiguration {
    RecordedControlConfiguration {
        let record = WidgetRecord(role: .control, kind: kind)
        record.families = []
        return record
    }
}

public struct StaticControlConfiguration<Content>: ControlWidgetConfiguration where Content: ControlWidgetTemplate {
    let kind: String

    public init(kind: String, @ControlWidgetTemplateBuilder content: @escaping () -> Content) {
        self.kind = kind
    }

    public init<Provider: ControlValueProvider>(
        kind: String, provider: Provider, @ControlWidgetTemplateBuilder content: @escaping (Provider.Value) -> Content
    ) {
        self.kind = kind
    }

    public var body: some ControlWidgetConfiguration { controlRecord(kind) }
}

public struct AppIntentControlConfiguration<Configuration, Content>: ControlWidgetConfiguration
where Configuration: ControlConfigurationIntent, Content: ControlWidgetTemplate {
    let kind: String

    public init<Provider: AppIntentControlValueProvider>(
        kind: String, provider: Provider, @ControlWidgetTemplateBuilder content: @escaping (Provider.Value) -> Content
    ) where Configuration == Provider.Configuration {
        self.kind = kind
    }

    public init(
        kind: String, intent: Configuration.Type = Configuration.self,
        @ControlWidgetTemplateBuilder content: @escaping (Configuration) -> Content
    ) {
        self.kind = kind
    }

    public var body: some ControlWidgetConfiguration { controlRecord(kind) }
}

extension StaticControlConfiguration: Sendable {}
extension AppIntentControlConfiguration: Sendable {}

extension ControlWidgetConfiguration {
    @MainActor public func displayName(_ displayName: LocalizedStringResource) -> some ControlWidgetConfiguration {
        let text = Text(displayName)
        return ChangedControlConfiguration(content: self) { $0.name = text }
    }

    @MainActor public func description(_ description: LocalizedStringResource) -> some ControlWidgetConfiguration {
        let text = Text(description)
        return ChangedControlConfiguration(content: self) { $0.about = text }
    }

    @MainActor public func promptsForUserConfiguration() -> some ControlWidgetConfiguration {
        ChangedControlConfiguration(content: self) { _ in }
    }

    @MainActor public func disfavoredLocations(_ locations: [WidgetLocation]) -> some ControlWidgetConfiguration {
        ChangedControlConfiguration(content: self) { _ in }
    }

    @MainActor public func pushHandler(
        _ pushHandlerType: any ControlPushHandler.Type
    ) -> some ControlWidgetConfiguration {
        ChangedControlConfiguration(content: self) { _ in }
    }
}

/// A template with one thing about it changed.
struct ChangedControlTemplate<Content: ControlWidgetTemplate>: ControlWidgetTemplate {
    typealias Body = Never

    let content: Content

    static var _controlType: any Any.Type { Content._controlType }

    static func _makeControlWidgetTemplate(
        control: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        Content._makeControlWidgetTemplate(control: control[\.content], inputs: inputs)
    }
}

extension ControlWidgetTemplate {
    @MainActor public func tint(_ tint: Color?) -> some ControlWidgetTemplate { ChangedControlTemplate(content: self) }

    @MainActor public func privacySensitive(_ sensitive: Bool = true) -> some ControlWidgetTemplate {
        ChangedControlTemplate(content: self)
    }

    @MainActor public func disabled(_ disabled: Bool) -> some ControlWidgetTemplate {
        ChangedControlTemplate(content: self)
    }
}

public struct ControlWidgetButton<Label, ActionLabel, Action>: ControlWidgetTemplate
where Label: View, ActionLabel: View {
    let action: Action

    public var body: some ControlWidgetTemplate { EmptyControlWidgetTemplate() }

    public static var _controlType: any Any.Type { Self.self }

    public init(
        action: Action, @ViewBuilder label: @escaping () -> Label,
        @ViewBuilder actionLabel: @escaping (Bool) -> ActionLabel
    ) where Action: AppIntent {
        self.action = action
    }

    public init(action: Action, @ViewBuilder label: @escaping () -> Label)
    where ActionLabel == ControlWidgetButtonDefaultActionLabel, Action: AppIntent {
        self.action = action
    }

    public init(action: Action, @ViewBuilder label: @escaping () -> Label)
    where ActionLabel == ControlWidgetButtonDefaultActionLabel, Action: OpenIntent {
        self.action = action
    }
}

extension ControlWidgetButton where Label == Text {
    public init(
        _ titleKey: LocalizedStringKey, action: Action, @ViewBuilder actionLabel: @escaping (Bool) -> ActionLabel
    ) where Action: AppIntent {
        self.init(action: action, label: { Text(titleKey) }, actionLabel: actionLabel)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public init(
        _ titleResource: LocalizedStringResource, action: Action,
        @ViewBuilder actionLabel: @escaping (Bool) -> ActionLabel
    ) where Action: AppIntent {
        self.init(action: action, label: { Text(titleResource) }, actionLabel: actionLabel)
    }

    @_disfavoredOverload
    public init(
        _ title: some StringProtocol, action: Action, @ViewBuilder actionLabel: @escaping (Bool) -> ActionLabel
    ) where Action: AppIntent {
        self.init(action: action, label: { Text(title) }, actionLabel: actionLabel)
    }
}

public struct ControlWidgetButtonDefaultActionLabel: View {
    public var body: some View { EmptyView() }
}

public struct ControlWidgetToggle<Label, ValueLabel, Action>: ControlWidgetTemplate
where Label: View, ValueLabel: View {
    let action: Action

    public var body: some ControlWidgetTemplate { EmptyControlWidgetTemplate() }

    public static var _controlType: any Any.Type { Self.self }

    public init(
        isOn: Bool, action: Action, @ViewBuilder label: @escaping () -> Label,
        @ViewBuilder valueLabel: @escaping (Bool) -> ValueLabel
    ) where Action: SetValueIntent, Action.ValueType == Bool {
        self.action = action
    }

    public init(isOn: Bool, action: Action, @ViewBuilder label: @escaping () -> Label)
    where ValueLabel == ControlWidgetToggleDefaultLabel, Action: SetValueIntent, Action.ValueType == Bool {
        self.action = action
    }
}

extension ControlWidgetToggle where Label == Text {
    public init(
        _ titleKey: LocalizedStringKey, isOn: Bool, action: Action,
        @ViewBuilder valueLabel: @escaping (Bool) -> ValueLabel
    ) where Action: SetValueIntent, Action.ValueType == Bool {
        self.init(isOn: isOn, action: action, label: { Text(titleKey) }, valueLabel: valueLabel)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public init(
        _ titleResource: LocalizedStringResource, isOn: Bool, action: Action,
        @ViewBuilder valueLabel: @escaping (Bool) -> ValueLabel
    ) where Action: SetValueIntent, Action.ValueType == Bool {
        self.init(isOn: isOn, action: action, label: { Text(titleResource) }, valueLabel: valueLabel)
    }

    @_disfavoredOverload
    public init(
        _ title: some StringProtocol, isOn: Bool, action: Action,
        @ViewBuilder valueLabel: @escaping (Bool) -> ValueLabel
    ) where Action: SetValueIntent, Action.ValueType == Bool {
        self.init(isOn: isOn, action: action, label: { Text(title) }, valueLabel: valueLabel)
    }
}

public struct ControlWidgetToggleDefaultLabel: View {
    public var body: some View { EmptyView() }
}
