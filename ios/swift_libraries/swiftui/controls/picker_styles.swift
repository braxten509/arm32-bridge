// Displays picker choices as a menu, wheel, row list, or set of segments.
//
// Used by built-in picker styles and by forms.
// Uses UIKit wheels and segments and the shared menu presentation.
//
// Main parts, in order: picker styles, option rows, and UIKit choice controls.

import CoreGraphics
import Foundation
import UIKit

private enum PickerTreatment {
    case menu, inline, segmented, wheel, palette, navigation, tabs
}

public struct DefaultPickerStyle: PickerStyle {
    public init() {}

    public static func _makeView<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return make(DisplayedPicker(model: value.value.model, treatment: .menu), "picker content", inputs)
    }

    public static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

extension PickerStyle where Self == DefaultPickerStyle {
    public static var automatic: Self { return Self() }
}

public struct InlinePickerStyle: PickerStyle {
    public init() {}

    public static func _makeView<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return make(DisplayedPicker(model: value.value.model, treatment: .inline), "picker content", inputs)
    }

    public static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

extension PickerStyle where Self == InlinePickerStyle {
    public static var inline: Self { return Self() }
}

public struct MenuPickerStyle: PickerStyle {
    public init() {}

    public static func _makeView<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return make(DisplayedPicker(model: value.value.model, treatment: .menu), "picker content", inputs)
    }

    public static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

extension PickerStyle where Self == MenuPickerStyle {
    public static var menu: Self { return Self() }
}

public struct SegmentedPickerStyle: PickerStyle {
    public init() {}

    public static func _makeView<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return make(DisplayedPicker(model: value.value.model, treatment: .segmented), "picker content", inputs)
    }

    public static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

extension PickerStyle where Self == SegmentedPickerStyle {
    public static var segmented: Self { return Self() }
}

public struct WheelPickerStyle: PickerStyle {
    public init() {}

    public static func _makeView<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return make(DisplayedPicker(model: value.value.model, treatment: .wheel), "picker content", inputs)
    }

    public static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

extension PickerStyle where Self == WheelPickerStyle {
    public static var wheel: Self { return Self() }
}

public struct PalettePickerStyle: PickerStyle {
    public init() {}

    public static func _makeView<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return make(DisplayedPicker(model: value.value.model, treatment: .palette), "picker content", inputs)
    }

    public static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

extension PickerStyle where Self == PalettePickerStyle {
    public static var palette: Self { return Self() }
}

public struct NavigationLinkPickerStyle: PickerStyle {
    public init() {}

    public static func _makeView<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return make(DisplayedPicker(model: value.value.model, treatment: .navigation), "picker content", inputs)
    }

    public static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

extension PickerStyle where Self == NavigationLinkPickerStyle {
    public static var navigationLink: Self { return Self() }
}

public struct TabsPickerStyle: PickerStyle {
    public init() {}

    public static func _makeView<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return make(DisplayedPicker(model: value.value.model, treatment: .tabs), "picker content", inputs)
    }

    public static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

extension PickerStyle where Self == TabsPickerStyle {
    public static var tabs: Self { return Self() }
}

public struct PopUpButtonPickerStyle: PickerStyle {
    public init() {}

    public static func _makeView<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return make(DisplayedPicker(model: value.value.model, treatment: .menu), "picker content", inputs)
    }

    public static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

extension PickerStyle where Self == PopUpButtonPickerStyle {
    public static var popUpButton: Self { return Self() }
}

public struct RadioGroupPickerStyle: PickerStyle {
    public init() {}

    public static func _makeView<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return make(DisplayedPicker(model: value.value.model, treatment: .inline), "picker content", inputs)
    }

    public static func _makeViewList<Value: Hashable>(
        value: _GraphValue<_PickerValue<Self, Value>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(value: value, inputs: inputs.inputs))
    }
}

extension PickerStyle where Self == RadioGroupPickerStyle {
    public static var radioGroup: Self { return Self() }
}

private struct DisplayedPicker<Value: Hashable>: View {
    let model: PickerModel<Value>
    let treatment: PickerTreatment
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let picker = view.value
            var inside = inputs
            inside.around.isLazy = false
            let made = make(picker.model.options, "picker choices", inside)
            let options = pickerOptions(made, Value.self)
            let bindings = picker.model.values
            let value = inputs.node.reading { bindings.first?.wrappedValue }
            let isMixed = inputs.node.reading { !bindings.dropFirst().allSatisfy { $0.wrappedValue == value } }
            let selection = isMixed ? nil : options.firstIndex { $0.value == value }
            let set: (Int) -> Void = { index in
                guard options.indices.contains(index) else { return }
                for binding in bindings where binding.wrappedValue != options[index].value {
                    binding.wrappedValue = options[index].value
                }
            }
            return make(PickerPresentation(title: picker.model.label, current: picker.model.currentLabel,
                                           options: options, selection: selection, set: set, treatment: picker.treatment
                                       ),
                        "picker presentation", inputs)
        }
    }
}

private struct PickerPresentation<Value: Hashable>: View {
    @Environment(\.[setting: SettingKind<PaletteEffectKey>()]) private var paletteEffect
    let title: AnyView
    let current: AnyView?
    let options: [PickerOption<Value>]
    let selection: Int?
    let set: (Int) -> Void
    let treatment: PickerTreatment
    @Environment(\.controlLabelsHidden) private var hidesLabel

    var body: some View {
        switch treatment {
        case .menu:
            HStack {
                if !hidesLabel {
                    title
                    Spacer(minLength: 8)
                }
                NativeMenuLabel(actions: menuActions, primaryAction: nil) {
                    HStack(spacing: 4) {
                        if let current {
                            current
                        } else if let selection {
                            PickerItem(item: options[selection].item)
                        } else {
                            Text("—")
                        }
                        Image(systemName: "chevron.up.chevron.down").font(.caption)
                    }
                    .foregroundStyle(TintShapeStyle())
                }
            }
        case .inline:
            VStack(alignment: .leading, spacing: 0) {
                if !hidesLabel { title }
                rows
            }
        case .navigation:
            NavigationLink(destination: List { rows }) {
                HStack {
                    if !hidesLabel { title }
                    Spacer()
                    if let current {
                        current
                    } else if let selection {
                        PickerItem(item: options[selection].item)
                    }
                }
            }
        case .segmented, .tabs:
            NativeChoiceControl(titles: options.map { $0.title }, selected: selection, choose: set, wheel: false)
        case .wheel:
            NativeChoiceControl(titles: options.map { $0.title }, selected: selection, choose: set, wheel: true)
        case .palette:
            HStack(spacing: 4) {
                ForEach(options.indices, id: \.self) { index in
                    Button { set(index) } label: {
                        if selection == index, case let .symbolVariant(variant) = paletteEffect.kind {
                            PickerItem(item: options[index].item).symbolVariant(variant)
                        } else {
                            PickerItem(item: options[index].item)
                        }
                    }
                        .buttonStyle(BorderedButtonStyle())
                        .background {
                            if selection == index, paletteEffect.kind == .automatic {
                                Capsule().fill(TintShapeStyle().opacity(0.14))
                            }
                        }
                }
            }
        }
    }

    private var rows: some View {
        ForEach(options.indices, id: \.self) { index in
            Button {
                set(index)
            } label: {
                HStack {
                    PickerItem(item: options[index].item)
                    Spacer()
                    if selection == index { Image(systemName: "checkmark").foregroundStyle(TintShapeStyle()) }
                }
                .padding(.vertical, 10)
            }
            .buttonStyle(PlainButtonStyle())
        }
    }

    private var menuActions: [UIMenuElement] {
        return options.enumerated().map { index, option in
            UIAction(title: option.title, image: nil, state: index == selection ? .on : .off) { _ in set(index) }
        }
    }
}

private struct PickerItem: View {
    let item: Item
    typealias Body = Never
    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return _ViewOutputs(items: { [view.value.item] })
    }
}

@MainActor private final class WheelChoices: NSObject, UIPickerViewDelegate, UIPickerViewDataSource {
    var titles: [String] = []
    var choose: (Int) -> Void = { _ in }

    func numberOfComponents(in pickerView: UIPickerView) -> Int { return 1 }
    func pickerView(_ pickerView: UIPickerView, numberOfRowsInComponent component: Int) -> Int {
        return titles.count
    }
    func pickerView(_ pickerView: UIPickerView, titleForRow row: Int, forComponent component: Int) -> String? {
        return titles.indices.contains(row) ? titles[row] : nil
    }
    func pickerView(_ pickerView: UIPickerView, didSelectRow row: Int, inComponent component: Int) {
        choose(row)
    }
}

private struct NativeChoiceControl: View {
    let titles: [String]
    let selected: Int?
    let choose: (Int) -> Void
    let wheel: Bool
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let model = view.value
            let node = inputs.node
            if model.wheel {
                let wheel = node.kept["wheel picker"] as? UIPickerView ?? UIPickerView(frame: .zero)
                let delegate = node.kept["wheel options"] as? WheelChoices ?? WheelChoices()
                node.kept["wheel picker"] = wheel
                node.kept["wheel options"] = delegate
                if wheel.delegate == nil {
                    wheel.delegate = delegate
                    wheel.dataSource = delegate
                }
                if delegate.titles != model.titles {
                    delegate.titles = model.titles
                    wheel.reloadAllComponents()
                }
                wheel.isUserInteractionEnabled = inputs.environment.isEnabled
                delegate.choose = model.choose
                if let selected = model.selected, wheel.selectedRow(inComponent: 0) != selected {
                    wheel.selectRow(selected, inComponent: 0, animated: inputs.transaction.animation != nil)
                }
                return _ViewOutputs(items: { [Item.showing(wheel, inputs) { offer in
                    return CGSize(width: offer.width ?? 320, height: 216)
                }] })
            }
            let segments = node.kept["segmented picker"] as? UISegmentedControl ?? UISegmentedControl(frame: .zero)
            node.kept["segmented picker"] = segments
            if node.kept["segment titles"] as? [String] != model.titles {
                node.kept["segment titles"] = model.titles
                segments.removeAllSegments()
                for (index, title) in model.titles.enumerated() {
                    segments.insertSegment(withTitle: title, at: index, animated: false)
                }
            }
            segments.isEnabled = inputs.environment.isEnabled
            segments.selectedSegmentIndex = model.selected ?? UISegmentedControl.noSegment
            ControlEvents.attach(to: segments, in: node).change = { [weak segments] _ in
                if let segments { model.choose(segments.selectedSegmentIndex) }
            }
            return _ViewOutputs(items: { [Item.showing(segments, inputs) { offer in
                let ideal = segments.intrinsicContentSize
                return CGSize(width: offer.width ?? ideal.width, height: max(31, ideal.height))
            }] })
        }
    }
}
