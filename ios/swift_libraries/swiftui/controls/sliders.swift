// Tracks a numeric value with a slider and optional marks.
//
// Used by Slider in a view or a form.
// Uses UISlider for dragging and SwiftUI layout for custom labels.
//
// Main parts, in order: public initializers, normalized values, and track placement.

import CoreGraphics
import UIKit

nonisolated public struct Slider<Label: View, ValueLabel: View>: View {
    private let title: Label
    private let minimum: ValueLabel
    private let maximum: ValueLabel
    private let current: AnyView?
    private let model: SliderModel

    private init<Value: BinaryFloatingPoint>(
        value: Binding<Value>, bounds: ClosedRange<Value>, enabled: ClosedRange<Value>?, step: Double?,
        neutral: Value?, ticks: [SliderTick<Value>], title: Label, minimum: ValueLabel, maximum: ValueLabel,
        current: AnyView?, editing: @escaping (Bool) -> Void
    ) {
        (self.title, self.minimum, self.maximum, self.current) = (title, minimum, maximum, current)
        model = SliderModel(value, bounds, enabled, step, neutral, ticks, editing)
    }

    nonisolated public var body: some View {
        return SliderRow(title: title, minimum: minimum, maximum: maximum, current: current, model: model)
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Binding<Value>, in bounds: ClosedRange<Value> = 0...1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }, minimumValueLabel: ValueLabel,
        maximumValueLabel: ValueLabel,
        @ViewBuilder label: () -> Label
    ) where Value.Stride: BinaryFloatingPoint {
        self.init(value: value, bounds: bounds, enabled: nil, step: nil, neutral: nil, ticks: [],
                  title: label(), minimum: minimumValueLabel, maximum: maximumValueLabel,
                  current: nil, editing: onEditingChanged)
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Binding<Value>, in bounds: ClosedRange<Value>, step: Value.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }, minimumValueLabel: ValueLabel,
        maximumValueLabel: ValueLabel,
        @ViewBuilder label: () -> Label
    ) where Value.Stride: BinaryFloatingPoint {
        self.init(value: value, bounds: bounds, enabled: nil, step: Double(step), neutral: nil, ticks: [],
                  title: label(), minimum: minimumValueLabel, maximum: maximumValueLabel,
                  current: nil, editing: onEditingChanged)
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Binding<Value>, in bounds: ClosedRange<Value> = 0...1,
        neutralValue: Value? = nil, enabledBounds: ClosedRange<Value>? = nil,
        @ViewBuilder label: () -> Label, @ViewBuilder currentValueLabel: () -> some View = { EmptyView() },
        @ViewBuilder minimumValueLabel: () -> ValueLabel = { EmptyView() },
        @ViewBuilder maximumValueLabel: () -> ValueLabel = { EmptyView() },
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Value.Stride: BinaryFloatingPoint {
        self.init(value: value, bounds: bounds, enabled: enabledBounds, step: nil, neutral: neutralValue, ticks: [],
                  title: label(), minimum: minimumValueLabel(), maximum: maximumValueLabel(),
                  current: AnyView(currentValueLabel()), editing: onEditingChanged)
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Binding<Value>, in bounds: ClosedRange<Value> = 0...1,
        neutralValue: Value? = nil, enabledBounds: ClosedRange<Value>? = nil,
        @ViewBuilder label: () -> Label, @ViewBuilder currentValueLabel: () -> some View = { EmptyView() },
        @ViewBuilder minimumValueLabel: () -> ValueLabel = { EmptyView() },
        @ViewBuilder maximumValueLabel: () -> ValueLabel = { EmptyView() },
        @SliderTickBuilder<Value> ticks: () -> some SliderTickContent,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Value.Stride: BinaryFloatingPoint {
        let marks = ticks() as? any SliderTickContent<Value>
        self.init(value: value, bounds: bounds, enabled: enabledBounds, step: nil, neutral: neutralValue,
                  ticks: marks.map { Array($0.body) } ?? [], title: label(),
                  minimum: minimumValueLabel(), maximum: maximumValueLabel(),
                  current: AnyView(currentValueLabel()), editing: onEditingChanged)
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Binding<Value>, in bounds: ClosedRange<Value>, step: Value.Stride = 1,
        neutralValue: Value? = nil, enabledBounds: ClosedRange<Value>? = nil,
        @ViewBuilder label: () -> Label, @ViewBuilder currentValueLabel: () -> some View = { EmptyView() },
        @ViewBuilder minimumValueLabel: () -> ValueLabel = { EmptyView() },
        @ViewBuilder maximumValueLabel: () -> ValueLabel = { EmptyView() },
        tick: (Value) -> SliderTick<Value>? = { _ in nil },
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Value.Stride: BinaryFloatingPoint {
        var ticks: [SliderTick<Value>] = []
        let distance = Value(step)
        if distance > 0 && distance.isFinite {
            var position = bounds.lowerBound
            while position <= bounds.upperBound && ticks.count < 1000 {
                ticks.append(tick(position) ?? SliderTick(position))
                let next = position + distance
                guard next > position else { break }
                position = next
            }
        }
        self.init(value: value, bounds: bounds, enabled: enabledBounds, step: Double(step), neutral: neutralValue,
                  ticks: ticks, title: label(), minimum: minimumValueLabel(), maximum: maximumValueLabel(),
                  current: AnyView(currentValueLabel()), editing: onEditingChanged)
    }
}

extension Slider where ValueLabel == EmptyView {
    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Binding<Value>, in bounds: ClosedRange<Value> = 0...1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }, @ViewBuilder label: () -> Label
    ) where Value.Stride: BinaryFloatingPoint {
        self.init(value: value, in: bounds, onEditingChanged: onEditingChanged,
                  minimumValueLabel: EmptyView(), maximumValueLabel: EmptyView(), label: label)
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Binding<Value>, in bounds: ClosedRange<Value>, step: Value.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }, @ViewBuilder label: () -> Label
    ) where Value.Stride: BinaryFloatingPoint {
        self.init(value: value, in: bounds, step: step, onEditingChanged: onEditingChanged,
                  minimumValueLabel: EmptyView(), maximumValueLabel: EmptyView(), label: label)
    }
}

extension Slider where Label == EmptyView, ValueLabel == EmptyView {
    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Binding<Value>, in bounds: ClosedRange<Value> = 0...1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Value.Stride: BinaryFloatingPoint {
        self.init(value: value, in: bounds, onEditingChanged: onEditingChanged, label: { EmptyView() })
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Binding<Value>, in bounds: ClosedRange<Value>, step: Value.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where Value.Stride: BinaryFloatingPoint {
        self.init(value: value, in: bounds, step: step, onEditingChanged: onEditingChanged, label: { EmptyView() })
    }
}

private struct SliderModel {
    let fraction: Binding<Double>
    let marks: [(position: Double, label: AnyView?)]
    let editing: (Bool) -> Void

    init<Value: BinaryFloatingPoint>(
        _ value: Binding<Value>, _ bounds: ClosedRange<Value>, _ enabled: ClosedRange<Value>?,
        _ step: Double?, _ neutral: Value?, _ ticks: [SliderTick<Value>], _ editing: @escaping (Bool) -> Void
    ) {
        let lower = Double(bounds.lowerBound)
        let upper = Double(bounds.upperBound)
        let distance = upper - lower
        let activeLower = min(upper, max(lower, Double(enabled?.lowerBound ?? bounds.lowerBound)))
        let activeUpper = max(lower, min(upper, Double(enabled?.upperBound ?? bounds.upperBound)))
        let normalize: (Double) -> Double = { value in
            guard distance > 0, distance.isFinite, value.isFinite else { return 0 }
            return min(1, max(0, (value - lower) / distance))
        }
        let eligibleTicks = ticks.map { Double($0.value) }.filter { $0 >= activeLower && $0 <= activeUpper }
        fraction = controlBinding(get: { normalize(Double(value.wrappedValue)) }, set: { amount, transaction in
            guard distance.isFinite && distance > 0 else { return }
            var next = lower + amount * distance
            if let step, step > 0, step.isFinite, amount < 1 {
                next = lower + ((next - lower) / step).rounded() * step
            } else if step == nil, let closest = eligibleTicks.min(by: { abs($0 - next) < abs($1 - next) }) {
                next = closest
            }
            let changed = Value(max(activeLower, min(activeUpper, next)))
            if value.wrappedValue != changed { value.transaction(transaction).wrappedValue = changed }
        })
        var shown = ticks.filter { bounds.contains($0.value) }
        if let neutral, bounds.contains(neutral), !shown.contains(where: { $0.value == neutral }) {
            shown.append(SliderTick(neutral))
        }
        marks = shown.map { (normalize(Double($0.value)), $0.label) }
        self.editing = editing
    }
}

private struct SliderRow<Label: View, ValueLabel: View>: View {
    let title: Label
    let minimum: ValueLabel
    let maximum: ValueLabel
    let current: AnyView?
    let model: SliderModel
    @Environment(\.controlLabelsHidden) private var hidesLabel

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            if !hidesLabel {
                HStack {
                    title
                    if let current {
                        Spacer(minLength: 8)
                        current
                    }
                }
            }
            HStack(spacing: 8) {
                minimum
                NativeSlider(model: model)
                maximum
            }
        }
    }
}

private struct NativeSlider: View {
    let model: SliderModel
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let model = view.value.model
            let node = inputs.node
            let control = node.kept["slider"] as? UISlider ?? UISlider(frame: .zero)
            node.kept["slider"] = control
            control.isEnabled = inputs.environment.isEnabled
            control.minimumTrackTintColor = inputs.environment.controlTint
            let visibility = inputs.environment[SliderThumbKey.self]
            let old = node.kept["thumb visibility"] as? Visibility
            if old != visibility {
                let thumb = visibility == .hidden
                    ? UIGraphicsImageRenderer(size: CGSize(width: 1, height: 1)).image { _ in } : nil
                control.setThumbImage(thumb, for: .normal)
                control.setThumbImage(thumb, for: .highlighted)
                control.setThumbImage(thumb, for: .disabled)
                node.kept["thumb visibility"] = visibility
            }
            control.value = Float(node.reading { model.fraction.wrappedValue })
            let events = ControlEvents.attach(to: control, in: node, tracksTouch: true)
            events.edit = model.editing
            events.change = { [weak control] _ in
                guard let control else { return }
                model.fraction.wrappedValue = Double(control.value)
                control.value = Float(model.fraction.wrappedValue)
            }
            let marks = model.marks.enumerated().map { index, mark in
                let label = mark.label.map { make($0, index, inputs) }
                let rule = make(Capsule().fill(Color.secondary).frame(width: 2, height: 5), "mark \(index)", inputs)
                return (mark.position, rule, label)
            }
            let item = Item.showing(control, inputs) { offer in
                let trackHeight = max(28, control.intrinsicContentSize.height)
                let labelHeight = marks.compactMap { $0.2 }.flatMap { $0.items() }
                    .map { $0.size(.unspecified).height }.max() ?? 0
                return CGSize(width: offer.width ?? 100, height: trackHeight + (marks.isEmpty ? 0 : 7 + labelHeight))
            }
            return _ViewOutputs(items: {
                [item.placed { place, look, host, draw in
                    let rect = place.rectangle
                    let height = max(28, control.intrinsicContentSize.height)
                    draw(Place(CGRect(rect.left, rect.top, rect.size.width, height)), look, host)
                    let track = control.trackRect(forBounds: CGRect(0, 0, rect.size.width, height))
                    let start = control.thumbRect(forBounds: control.bounds, trackRect: track, value: 0).middle.x
                    let end = control.thumbRect(forBounds: control.bounds, trackRect: track, value: 1).middle.x
                    for (position, rule, label) in marks {
                        let center = rect.left + start + CGFloat(position) * (end - start)
                        let outputs = [(rule, CGFloat.zero)] + (label.map { [($0, CGFloat(7))] } ?? [])
                        for (output, offset) in outputs {
                            let mark = layered(output.items(), .center)
                            let size = mark.size(.unspecified)
                            mark.place(Place(CGRect(center - size.width / 2, rect.top + height + offset,
                                                   size.width, size.height)), look, host)
                        }
                    }
                }]
            })
        }
    }
}

private struct SliderThumbKey: EnvironmentKey { static let defaultValue = Visibility.automatic }

extension View {
    nonisolated public func sliderThumbVisibility(_ visibility: Visibility) -> some View {
        return environment(\.[setting: SettingKind<SliderThumbKey>()], visibility)
    }
}
