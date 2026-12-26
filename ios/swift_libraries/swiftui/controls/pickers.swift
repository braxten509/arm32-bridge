// Selects a tagged value and passes its choices to a picker style.
//
// Used by Picker in forms, menus, and standalone views.
// Uses container tags to match selection values with their labels.
//
// Main parts, in order: picker initializers, style selection, and option discovery.

import CoreGraphics
import DeveloperToolsSupport
import Foundation
import UIKit

nonisolated public struct Picker<Label: View, SelectionValue: Hashable, Content: View>: View {
    let title: Label
    let selections: [Binding<SelectionValue>]
    let options: Content
    let currentLabel: AnyView?

    private init(title: Label, selections: [Binding<SelectionValue>], options: Content, currentLabel: AnyView?) {
        (self.title, self.selections, self.options, self.currentLabel) = (title, selections, options, currentLabel)
    }

    nonisolated public init(selection: Binding<SelectionValue>, label: Label, @ViewBuilder content: () -> Content) {
        self.init(title: label, selections: [selection], options: content(), currentLabel: nil)
    }

    nonisolated public init(
        selection: Binding<SelectionValue>, @ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label
    ) {
        self.init(title: label(), selections: [selection], options: content(), currentLabel: nil)
    }

    nonisolated public init(
        selection: Binding<SelectionValue>, @ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label,
        @ViewBuilder currentValueLabel: () -> some View
    ) {
        self.init(title: label(), selections: [selection], options: content(),
                  currentLabel: AnyView(currentValueLabel()))
    }

    nonisolated public init<Sources: RandomAccessCollection>(
        sources: Sources, selection: KeyPath<Sources.Element, Binding<SelectionValue>>,
        @ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label
    ) {
        self.init(title: label(), selections: sources.map { $0[keyPath: selection] }, options: content(),
                  currentLabel: nil)
    }

    nonisolated public init<Sources: RandomAccessCollection>(
        sources: Sources, selection: KeyPath<Sources.Element, Binding<SelectionValue>>,
        @ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label,
        @ViewBuilder currentValueLabel: () -> some View
    ) {
        self.init(title: label(), selections: sources.map { $0[keyPath: selection] }, options: content(),
                  currentLabel: AnyView(currentValueLabel()))
    }

    nonisolated public var body: some View {
        return StyledPicker(title: title, selections: selections, options: options, current: currentLabel)
    }
}

extension Picker where Label == Text {

    nonisolated public init(
        _ title: LocalizedStringKey, 
        selection: Binding<SelectionValue>,
        @ViewBuilder content: () -> Content
    ) {
        self.init(title: Text(title),
                  selections: [selection], options: content(),
                  currentLabel: nil)
    }

    nonisolated public init(
        _ title: LocalizedStringKey, 
        selection: Binding<SelectionValue>,
        @ViewBuilder content: () -> Content, @ViewBuilder currentValueLabel: () -> some View
    ) {
        self.init(title: Text(title),
                  selections: [selection], options: content(),
                  currentLabel: AnyView(currentValueLabel()))
    }

    nonisolated public init<Sources: RandomAccessCollection>(
        _ title: LocalizedStringKey, sources: Sources, 
        selection: KeyPath<Sources.Element, Binding<SelectionValue>>,
        @ViewBuilder content: () -> Content
    ) {
        self.init(title: Text(title),
                  selections: sources.map { $0[keyPath: selection] }, options: content(),
                  currentLabel: nil)
    }

    nonisolated public init<Sources: RandomAccessCollection>(
        _ title: LocalizedStringKey, sources: Sources, 
        selection: KeyPath<Sources.Element, Binding<SelectionValue>>,
        @ViewBuilder content: () -> Content, @ViewBuilder currentValueLabel: () -> some View
    ) {
        self.init(title: Text(title),
                  selections: sources.map { $0[keyPath: selection] }, options: content(),
                  currentLabel: AnyView(currentValueLabel()))
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, 
        selection: Binding<SelectionValue>,
        @ViewBuilder content: () -> Content
    ) {
        self.init(title: Text(title),
                  selections: [selection], options: content(),
                  currentLabel: nil)
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, 
        selection: Binding<SelectionValue>,
        @ViewBuilder content: () -> Content, @ViewBuilder currentValueLabel: () -> some View
    ) {
        self.init(title: Text(title),
                  selections: [selection], options: content(),
                  currentLabel: AnyView(currentValueLabel()))
    }

    @_disfavoredOverload
    nonisolated public init<Sources: RandomAccessCollection, Title: StringProtocol>(
        _ title: Title, sources: Sources, 
        selection: KeyPath<Sources.Element, Binding<SelectionValue>>,
        @ViewBuilder content: () -> Content
    ) {
        self.init(title: Text(title),
                  selections: sources.map { $0[keyPath: selection] }, options: content(),
                  currentLabel: nil)
    }

    @_disfavoredOverload
    nonisolated public init<Sources: RandomAccessCollection, Title: StringProtocol>(
        _ title: Title, sources: Sources, 
        selection: KeyPath<Sources.Element, Binding<SelectionValue>>,
        @ViewBuilder content: () -> Content, @ViewBuilder currentValueLabel: () -> some View
    ) {
        self.init(title: Text(title),
                  selections: sources.map { $0[keyPath: selection] }, options: content(),
                  currentLabel: AnyView(currentValueLabel()))
    }
}

extension Picker where Label == SwiftUI.Label<Text, Image> {

    nonisolated public init(
        _ title: LocalizedStringKey, image: ImageResource, 
        selection: Binding<SelectionValue>,
        @ViewBuilder content: () -> Content
    ) {
        self.init(title: Label { Text(title) } icon: { Image(image) },
                  selections: [selection], options: content(),
                  currentLabel: nil)
    }

    nonisolated public init(
        _ title: LocalizedStringKey, image: ImageResource, 
        selection: Binding<SelectionValue>,
        @ViewBuilder content: () -> Content, @ViewBuilder currentValueLabel: () -> some View
    ) {
        self.init(title: Label { Text(title) } icon: { Image(image) },
                  selections: [selection], options: content(),
                  currentLabel: AnyView(currentValueLabel()))
    }

    nonisolated public init<Sources: RandomAccessCollection>(
        _ title: LocalizedStringKey, image: ImageResource, sources: Sources, 
        selection: KeyPath<Sources.Element, Binding<SelectionValue>>,
        @ViewBuilder content: () -> Content
    ) where Sources.Element == Binding<SelectionValue> {
        self.init(title: Label { Text(title) } icon: { Image(image) },
                  selections: sources.map { $0[keyPath: selection] }, options: content(),
                  currentLabel: nil)
    }

    nonisolated public init<Sources: RandomAccessCollection>(
        _ title: LocalizedStringKey, image: ImageResource, sources: Sources, 
        selection: KeyPath<Sources.Element, Binding<SelectionValue>>,
        @ViewBuilder content: () -> Content, @ViewBuilder currentValueLabel: () -> some View
    ) where Sources.Element == Binding<SelectionValue> {
        self.init(title: Label { Text(title) } icon: { Image(image) },
                  selections: sources.map { $0[keyPath: selection] }, options: content(),
                  currentLabel: AnyView(currentValueLabel()))
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, image: ImageResource, 
        selection: Binding<SelectionValue>,
        @ViewBuilder content: () -> Content
    ) {
        self.init(title: Label { Text(title) } icon: { Image(image) },
                  selections: [selection], options: content(),
                  currentLabel: nil)
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, image: ImageResource, 
        selection: Binding<SelectionValue>,
        @ViewBuilder content: () -> Content, @ViewBuilder currentValueLabel: () -> some View
    ) {
        self.init(title: Label { Text(title) } icon: { Image(image) },
                  selections: [selection], options: content(),
                  currentLabel: AnyView(currentValueLabel()))
    }

    @_disfavoredOverload
    nonisolated public init<Sources: RandomAccessCollection, Title: StringProtocol>(
        _ title: Title, image: ImageResource, sources: Sources, 
        selection: KeyPath<Sources.Element, Binding<SelectionValue>>,
        @ViewBuilder content: () -> Content
    ) where Sources.Element == Binding<SelectionValue> {
        self.init(title: Label { Text(title) } icon: { Image(image) },
                  selections: sources.map { $0[keyPath: selection] }, options: content(),
                  currentLabel: nil)
    }

    @_disfavoredOverload
    nonisolated public init<Sources: RandomAccessCollection, Title: StringProtocol>(
        _ title: Title, image: ImageResource, sources: Sources, 
        selection: KeyPath<Sources.Element, Binding<SelectionValue>>,
        @ViewBuilder content: () -> Content, @ViewBuilder currentValueLabel: () -> some View
    ) where Sources.Element == Binding<SelectionValue> {
        self.init(title: Label { Text(title) } icon: { Image(image) },
                  selections: sources.map { $0[keyPath: selection] }, options: content(),
                  currentLabel: AnyView(currentValueLabel()))
    }
}

public protocol PickerStyle {
    static func _makeView<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs

    static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs
}

extension PickerStyle {
    public static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

public struct _PickerValue<Style: PickerStyle, SelectionValue: Hashable> {
    let model: PickerModel<SelectionValue>
}

private protocol PickerStyleBox {
    func makePicker<Value: Hashable>(_ model: PickerModel<Value>, _ inputs: _ViewInputs) -> _ViewOutputs
}

private struct InstalledPickerStyle<Style: PickerStyle>: PickerStyleBox {
    func makePicker<Value: Hashable>(_ model: PickerModel<Value>, _ inputs: _ViewInputs) -> _ViewOutputs {
        return Style._makeView(value: _GraphValue(_PickerValue<Style, Value>(model: model)), inputs: inputs)
    }
}

private struct PickerStyleSetting: EnvironmentKey {
    static let defaultValue: any PickerStyleBox = InstalledPickerStyle<DefaultPickerStyle>()
}

private extension EnvironmentValues {
    var installedPickerStyle: any PickerStyleBox {
        get { self[PickerStyleSetting.self] }
        set { self[PickerStyleSetting.self] = newValue }
    }
}

extension View {
    nonisolated public func pickerStyle<Style: PickerStyle>(_ style: Style) -> some View {
        return environment(\.installedPickerStyle, InstalledPickerStyle<Style>())
    }
}

struct ControlTitleTrait: _ViewTraitKey {
    static let defaultValue: String? = nil
}

struct PickerModel<Value: Hashable> {
    let label: AnyView
    let options: AnyView
    let currentLabel: AnyView?
    let values: [Binding<Value>]
}

private struct StyledPicker<Label: View, Value: Hashable, Options: View>: View {
    let title: Label
    let selections: [Binding<Value>]
    let options: Options
    let current: AnyView?
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let value = view.value
            let model = PickerModel(label: AnyView(value.title), options: AnyView(value.options),
                                    currentLabel: value.current, values: value.selections)
            return inputs.environment.installedPickerStyle.makePicker(model, inputs)
        }
    }
}

struct PickerOption<Value: Hashable> {
    let value: Value
    let title: String
    let item: Item
}

func pickerOptions<Value: Hashable>(_ content: _ViewOutputs, _ type: Value.Type) -> [PickerOption<Value>] {
    return content.items().compactMap { item in
        guard !item.isLeaving, !item.trait(IsAuxiliaryContentTraitKey.self) else { return nil }
        let tagged = ContainerValues(of: item).tag(for: type)
        guard let value = tagged ?? item.identities.compactMap({ $0.base as? Value }).first else { return nil }
        return PickerOption(value: value, title: item.trait(ControlTitleTrait.self) ?? String(describing: value),
                            item: item)
    }
}
