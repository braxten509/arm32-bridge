// Steps through a range or calls a pair of editing actions.
//
// Used by Steppers in a view or form.
// Uses UIStepper for tracking, repeating, and accessibility.
//
// Main parts, in order: action and value initializers, labels, and the UIKit control.

import CoreGraphics
import Foundation
import UIKit

nonisolated public struct Stepper<Label: View>: View {
    let label: Label
    let increment: (() -> Void)?
    let decrement: (() -> Void)?
    let editing: (Bool) -> Void
    let available: () -> (Bool, Bool)
    let displayedValue: (() -> String)?

    private init(
        label: Label, increment: (() -> Void)?, decrement: (() -> Void)?, editing: @escaping (Bool) -> Void,
        available: @escaping () -> (Bool, Bool), displayedValue: (() -> String)? = nil
    ) {
        (self.label, self.increment, self.decrement, self.editing) = (label, increment, decrement, editing)
        (self.available, self.displayedValue) = (available, displayedValue)
    }

    nonisolated public init(
        @ViewBuilder label: () -> Label, onIncrement: (() -> Void)?, onDecrement: (() -> Void)?,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(onIncrement: onIncrement, onDecrement: onDecrement, onEditingChanged: onEditingChanged, label: label)
    }

    @_disfavoredOverload nonisolated public init(
        onIncrement: (() -> Void)?, onDecrement: (() -> Void)?, onEditingChanged: @escaping (Bool) -> Void = { _ in },
        @ViewBuilder label: () -> Label
    ) {
        self.init(label: label(), increment: onIncrement, decrement: onDecrement, editing: onEditingChanged,
                  available: { (onDecrement != nil, onIncrement != nil) })
    }

    private init<Value: Strideable>(
        value: Binding<Value>, bounds: ClosedRange<Value>?, step: Value.Stride,
        label: Label, editing: @escaping (Bool) -> Void, displayedValue: (() -> String)? = nil
    ) {
        let change: (Value.Stride) -> Void = { distance in
            let current = value.wrappedValue
            if let bounds {
                let limit = distance < 0 ? bounds.lowerBound : bounds.upperBound
                let remaining = current.distance(to: limit)
                if (distance < 0 && distance <= remaining) || (distance >= 0 && distance >= remaining) {
                    value.wrappedValue = limit
                    return
                }
            }
            value.wrappedValue = current.advanced(by: distance)
        }
        self.init(label: label, increment: { change(step) }, decrement: { change(0 - step) }, editing: editing,
                  available: {
                      guard let bounds else { return (true, true) }
                      let current = value.wrappedValue
                      return (current > bounds.lowerBound, current < bounds.upperBound)
                  }, displayedValue: displayedValue)
    }

    nonisolated public var body: some View {
        return StepperRow(label: label, increment: increment, decrement: decrement, editing: editing,
                          available: available, displayedValue: displayedValue)
    }
}

extension Stepper {
    nonisolated public init<Value: Strideable>(
        value: Binding<Value>, step: Value.Stride = 1,
        @ViewBuilder label: () -> Label, onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(value: value, bounds: nil, step: step, label: label(), editing: onEditingChanged)
    }
}

extension Stepper {
    @_disfavoredOverload nonisolated public init<Value: Strideable>(
        value: Binding<Value>, step: Value.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }, @ViewBuilder label: () -> Label
    ) {
        self.init(value: value, bounds: nil, step: step, label: label(), editing: onEditingChanged)
    }
}

extension Stepper {
    nonisolated public init<Format: ParseableFormatStyle>(
        value: Binding<Format.FormatInput>,
        step: Format.FormatInput.Stride = 1, format: Format,
        @ViewBuilder label: () -> Label, onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Format.FormatInput: BinaryFloatingPoint, Format.FormatOutput == String {
        self.init(value: value, bounds: nil, step: step, label: label(), editing: onEditingChanged,
                  displayedValue: { format.format(value.wrappedValue) })
    }
}

extension Stepper {
    nonisolated public init<Value: Strideable>(
        value: Binding<Value>, in bounds: ClosedRange<Value>, step: Value.Stride = 1,
        @ViewBuilder label: () -> Label, onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(value: value, bounds: bounds, step: step, label: label(), editing: onEditingChanged)
    }
}

extension Stepper {
    @_disfavoredOverload nonisolated public init<Value: Strideable>(
        value: Binding<Value>, in bounds: ClosedRange<Value>, step: Value.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }, @ViewBuilder label: () -> Label
    ) {
        self.init(value: value, bounds: bounds, step: step, label: label(), editing: onEditingChanged)
    }
}

extension Stepper {
    nonisolated public init<Format: ParseableFormatStyle>(
        value: Binding<Format.FormatInput>, in bounds: ClosedRange<Format.FormatInput>,
        step: Format.FormatInput.Stride = 1, format: Format,
        @ViewBuilder label: () -> Label, onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Format.FormatInput: BinaryFloatingPoint, Format.FormatOutput == String {
        self.init(value: value, bounds: bounds, step: step, label: label(), editing: onEditingChanged,
                  displayedValue: { format.format(value.wrappedValue) })
    }
}

extension Stepper where Label == Text {
    nonisolated public init(
        _ title: LocalizedStringKey, onIncrement: (() -> Void)?, onDecrement: (() -> Void)?,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(onIncrement: onIncrement, onDecrement: onDecrement,
                  onEditingChanged: onEditingChanged) { Text(title) }
    }

    nonisolated public init<Value: Strideable>(
        _ title: LocalizedStringKey, value: Binding<Value>, step: Value.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(value: value, bounds: nil, step: step, label: Text(title), editing: onEditingChanged)
    }

    nonisolated public init<Value: Strideable>(
        _ title: LocalizedStringKey, value: Binding<Value>,
        in bounds: ClosedRange<Value>, step: Value.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(value: value, bounds: bounds, step: step, label: Text(title), editing: onEditingChanged)
    }

    nonisolated public init<Format: ParseableFormatStyle>(
        _ title: LocalizedStringKey, value: Binding<Format.FormatInput>, step: Format.FormatInput.Stride = 1,
        format: Format,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Format.FormatInput: BinaryFloatingPoint, Format.FormatOutput == String {
        self.init(value: value, step: step, format: format, label: { Text(title) },
                  onEditingChanged: onEditingChanged)
    }

    nonisolated public init<Format: ParseableFormatStyle>(
        _ title: LocalizedStringKey, value: Binding<Format.FormatInput>,
        in bounds: ClosedRange<Format.FormatInput>, step: Format.FormatInput.Stride = 1, format: Format,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Format.FormatInput: BinaryFloatingPoint, Format.FormatOutput == String {
        self.init(value: value, in: bounds, step: step, format: format, label: { Text(title) },
                  onEditingChanged: onEditingChanged)
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, onIncrement: (() -> Void)?, onDecrement: (() -> Void)?,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(onIncrement: onIncrement, onDecrement: onDecrement,
                  onEditingChanged: onEditingChanged) { Text(title) }
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Value: Strideable>(
        _ title: Title, value: Binding<Value>, step: Value.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(value: value, bounds: nil, step: step, label: Text(title), editing: onEditingChanged)
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Value: Strideable>(
        _ title: Title, value: Binding<Value>,
        in bounds: ClosedRange<Value>, step: Value.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(value: value, bounds: bounds, step: step, label: Text(title), editing: onEditingChanged)
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Format: ParseableFormatStyle>(
        _ title: Title, value: Binding<Format.FormatInput>, step: Format.FormatInput.Stride = 1, format: Format,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Format.FormatInput: BinaryFloatingPoint, Format.FormatOutput == String {
        self.init(value: value, step: step, format: format, label: { Text(title) },
                  onEditingChanged: onEditingChanged)
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol, Format: ParseableFormatStyle>(
        _ title: Title, value: Binding<Format.FormatInput>,
        in bounds: ClosedRange<Format.FormatInput>, step: Format.FormatInput.Stride = 1, format: Format,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Format.FormatInput: BinaryFloatingPoint, Format.FormatOutput == String {
        self.init(value: value, in: bounds, step: step, format: format, label: { Text(title) },
                  onEditingChanged: onEditingChanged)
    }

    @_disfavoredOverload
    nonisolated public init(
        _ title: LocalizedStringResource, onIncrement: (() -> Void)?, onDecrement: (() -> Void)?,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(onIncrement: onIncrement, onDecrement: onDecrement,
                  onEditingChanged: onEditingChanged) { Text(verbatim: String(localized: title)) }
    }

    @_disfavoredOverload
    nonisolated public init<Value: Strideable>(
        _ title: LocalizedStringResource, value: Binding<Value>, step: Value.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(
            value: value,
            bounds: nil,
            step: step,
            label: Text(verbatim: String(localized: title)),
            editing: onEditingChanged
        )
    }

    @_disfavoredOverload
    nonisolated public init<Value: Strideable>(
        _ title: LocalizedStringResource, value: Binding<Value>,
        in bounds: ClosedRange<Value>, step: Value.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) {
        self.init(
            value: value,
            bounds: bounds,
            step: step,
            label: Text(verbatim: String(localized: title)),
            editing: onEditingChanged
        )
    }

    @_disfavoredOverload
    nonisolated public init<Format: ParseableFormatStyle>(
        _ title: LocalizedStringResource, value: Binding<Format.FormatInput>, step: Format.FormatInput.Stride = 1,
        format: Format,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Format.FormatInput: BinaryFloatingPoint, Format.FormatOutput == String {
        self.init(value: value, step: step, format: format, label: { Text(verbatim: String(localized: title)) },
                  onEditingChanged: onEditingChanged)
    }

    @_disfavoredOverload
    nonisolated public init<Format: ParseableFormatStyle>(
        _ title: LocalizedStringResource, value: Binding<Format.FormatInput>,
        in bounds: ClosedRange<Format.FormatInput>, step: Format.FormatInput.Stride = 1, format: Format,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Format.FormatInput: BinaryFloatingPoint, Format.FormatOutput == String {
        self.init(value: value, in: bounds, step: step, format: format,
        label: { Text(verbatim: String(localized: title)) },
                  onEditingChanged: onEditingChanged)
    }

}

private struct StepperRow<Label: View>: View {
    let label: Label
    let increment: (() -> Void)?
    let decrement: (() -> Void)?
    let editing: (Bool) -> Void
    let available: () -> (Bool, Bool)
    let displayedValue: (() -> String)?
    @Environment(\.controlLabelsHidden) private var hidesLabel

    var body: some View {
        HStack {
            if !hidesLabel {
                label
                Spacer(minLength: 8)
                if let displayedValue { Text(displayedValue()) }
            }
            UIKitStepper(increment: increment, decrement: decrement, editing: editing, available: available,
                          displayedValue: displayedValue)
        }
    }
}

private struct UIKitStepper: View {
    let increment: (() -> Void)?
    let decrement: (() -> Void)?
    let editing: (Bool) -> Void
    let available: () -> (Bool, Bool)
    let displayedValue: (() -> String)?
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let stepper = view.value
            let node = inputs.node
            let control = node.kept["stepper"] as? UIStepper ?? UIStepper(frame: .zero)
            node.kept["stepper"] = control
            let updateBounds: (UIStepper, Node) -> Void = { control, node in
                let (back, forward) = node.reading { stepper.available() }
                control.minimumValue = back ? -1 : 0
                control.maximumValue = forward ? 1 : 0
                control.value = 0
                control.isEnabled = inputs.environment.isEnabled && (back || forward)
            }
            updateBounds(control, node)
            control.tintColor = inputs.environment.controlTint
            control.accessibilityValue = node.reading { stepper.displayedValue?() }
            let events = ControlEvents.attach(to: control, in: node, tracksTouch: true)
            events.edit = stepper.editing
            events.change = { [weak control, weak node] _ in
                guard let control, let node, control.value != 0 else { return }
                if control.value > 0 { stepper.increment?() } else { stepper.decrement?() }
                updateBounds(control, node)
            }
            return _ViewOutputs(items: { [Item.showing(control, inputs) { _ in control.intrinsicContentSize }] })
        }
    }
}
