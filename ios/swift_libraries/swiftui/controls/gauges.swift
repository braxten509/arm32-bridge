// Shows a bounded measurement with labels and an installed gauge style.
//
// Used by Gauge and by program-defined gauge styles.
// Uses shape paths for rings and the environment for gauge colors.
//
// Main parts, in order: measurement values, style selection, and gauge layouts.

import CoreGraphics

nonisolated public struct Gauge<Label: View, CurrentValueLabel: View, BoundsLabel: View, MarkedValueLabels: View>: View {
    private let normalized: Double
    private let title: Label
    private let current: CurrentValueLabel?
    private let minimum: BoundsLabel?
    private let maximum: BoundsLabel?
    private let marks: MarkedValueLabels?

    private init<Value: BinaryFloatingPoint>(
        value: Value, bounds: ClosedRange<Value>, label: Label, current: CurrentValueLabel?,
        minimum: BoundsLabel?, maximum: BoundsLabel?, marks: MarkedValueLabels?
    ) {
        let span = Double(bounds.upperBound) - Double(bounds.lowerBound)
        let position = (Double(value) - Double(bounds.lowerBound)) / span
        normalized = span <= 0 || position.isNaN ? 0 : min(1, max(0, position))
        (title, self.current, self.minimum, self.maximum, self.marks) = (label, current, minimum, maximum, marks)
    }

    nonisolated public var body: some View {
        return GaugeContents(value: normalized, label: title, current: current, minimum: minimum,
                             maximum: maximum, marks: marks)
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Value, in bounds: ClosedRange<Value> = 0...1, @ViewBuilder label: () -> Label
    ) where CurrentValueLabel == EmptyView,
            BoundsLabel == EmptyView,
            MarkedValueLabels == EmptyView {
        self.init(value: value, bounds: bounds, label: label(), current: nil,
                  minimum: nil, maximum: nil,
                  marks: nil)
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Value, in bounds: ClosedRange<Value> = 0...1, @ViewBuilder label: () -> Label,
        @ViewBuilder currentValueLabel: () -> CurrentValueLabel
    ) where BoundsLabel == EmptyView,
            MarkedValueLabels == EmptyView {
        self.init(value: value, bounds: bounds, label: label(), current: currentValueLabel(),
                  minimum: nil, maximum: nil,
                  marks: nil)
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Value, in bounds: ClosedRange<Value> = 0...1, @ViewBuilder label: () -> Label,
        @ViewBuilder currentValueLabel: () -> CurrentValueLabel,
        @ViewBuilder markedValueLabels: () -> MarkedValueLabels
    ) where BoundsLabel == EmptyView {
        self.init(value: value, bounds: bounds, label: label(), current: currentValueLabel(),
                  minimum: nil, maximum: nil,
                  marks: markedValueLabels())
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Value, in bounds: ClosedRange<Value> = 0...1, @ViewBuilder label: () -> Label,
        @ViewBuilder currentValueLabel: () -> CurrentValueLabel,
        @ViewBuilder minimumValueLabel: () -> BoundsLabel, @ViewBuilder maximumValueLabel: () -> BoundsLabel
    ) where MarkedValueLabels == EmptyView {
        self.init(value: value, bounds: bounds, label: label(), current: currentValueLabel(),
                  minimum: minimumValueLabel(), maximum: maximumValueLabel(),
                  marks: nil)
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Value, in bounds: ClosedRange<Value> = 0...1, @ViewBuilder label: () -> Label,
        @ViewBuilder currentValueLabel: () -> CurrentValueLabel,
        @ViewBuilder minimumValueLabel: () -> BoundsLabel, @ViewBuilder maximumValueLabel: () -> BoundsLabel,
        @ViewBuilder markedValueLabels: () -> MarkedValueLabels
    ) {
        self.init(value: value, bounds: bounds, label: label(), current: currentValueLabel(),
                  minimum: minimumValueLabel(), maximum: maximumValueLabel(),
                  marks: markedValueLabels())
    }
}

@preconcurrency @MainActor public protocol GaugeStyle {
    associatedtype Body: View
    typealias Configuration = GaugeStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

public struct GaugeStyleConfiguration {

    @MainActor @preconcurrency public struct Label: View {
        let content: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "label", inputs) }
        }
    }

    @MainActor @preconcurrency public struct CurrentValueLabel: View {
        let content: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "current label", inputs) }
        }
    }

    @MainActor @preconcurrency public struct MinimumValueLabel: View {
        let content: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "minimum label", inputs) }
        }
    }

    @MainActor @preconcurrency public struct MaximumValueLabel: View {
        let content: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "maximum label", inputs) }
        }
    }

    @MainActor @preconcurrency public struct MarkedValueLabel: View {
        let content: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "mark label", inputs) }
        }
    }

    public var label: Label
    public var currentValueLabel: CurrentValueLabel?
    public var minimumValueLabel: MinimumValueLabel?
    public var maximumValueLabel: MaximumValueLabel?
    public var markedValueLabels: [MarkedValueLabel]
    public var value: Double
}

private struct GaugeStyleSetting: EnvironmentKey {
    static let defaultValue: (@MainActor (GaugeStyleConfiguration) -> AnyView)? = nil
}

private extension EnvironmentValues {
    var installedGaugeStyle: (@MainActor (GaugeStyleConfiguration) -> AnyView)? {
        get { self[GaugeStyleSetting.self] }
        set { self[GaugeStyleSetting.self] = newValue }
    }
}

extension View {
    nonisolated public func gaugeStyle<Style: GaugeStyle>(_ style: Style) -> some View {
        return environment(\.installedGaugeStyle, { AnyView(style.makeBody(configuration: $0)) })
    }
}

private struct GaugeContents<Label: View, Current: View, Bounds: View, Marks: View>: View {
    let value: Double
    let label: Label
    let current: Current?
    let minimum: Bounds?
    let maximum: Bounds?
    let marks: Marks?
    @Environment(\.installedGaugeStyle) private var style

    var body: some View {
        let configuration = GaugeStyleConfiguration(
            label: .init(content: AnyView(label)), currentValueLabel: current.map { .init(content: AnyView($0)) },
            minimumValueLabel: minimum.map { .init(content: AnyView($0)) },
            maximumValueLabel: maximum.map { .init(content: AnyView($0)) },
            markedValueLabels: marks.map { [.init(content: AnyView($0))] } ?? [], value: value)
        if let style {
            style(configuration).environment(\.installedGaugeStyle, nil)
        } else {
            DefaultGaugeStyle().makeBody(configuration: configuration)
        }
    }
}

private enum GaugeTreatment {
    case linearCapacity, linearMarker, circularCapacity, circularMarker
}

private struct GaugeAppearance: View {
    let configuration: GaugeStyleConfiguration
    let treatment: GaugeTreatment
    let accessory: Bool

    var body: some View {
        switch treatment {
        case .linearCapacity, .linearMarker:
            VStack(alignment: .leading, spacing: 4) {
                if !accessory { configuration.label }
                GeometryReader { geometry in
                    let width = geometry.size.width
                    ZStack(alignment: .leading) {
                        Capsule().fill(Color.secondary.opacity(0.24))
                        if treatment == .linearCapacity {
                            Capsule().fill(TintShapeStyle()).frame(width: width * CGFloat(configuration.value))
                        } else {
                            let margin: CGFloat = 4
                            Circle().fill(TintShapeStyle()).frame(width: margin * 2, height: margin * 2)
                                .offset(x: max(0, width - margin * 2) * CGFloat(configuration.value))
                        }
                    }
                }
                .frame(height: accessory ? 6 : 4)
                HStack {
                    configuration.minimumValueLabel
                    Spacer()
                    configuration.currentValueLabel
                    Spacer()
                    configuration.maximumValueLabel
                }
            }
        case .circularCapacity, .circularMarker:
            ZStack {
                let length: CGFloat = accessory ? 48 : 60
                let end: CGFloat = treatment == .circularMarker ? 0.75 : 1
                Circle().trim(to: end).stroke(Color.secondary.opacity(0.24), lineWidth: 4)
                    .rotationEffect(.degrees(treatment == .circularMarker ? 135 : -90))
                if treatment == .circularCapacity {
                    Circle().trim(to: CGFloat(configuration.value)).stroke(TintShapeStyle(), lineWidth: 4)
                        .rotationEffect(.degrees(-90))
                } else {
                    Circle().fill(TintShapeStyle()).frame(width: 6, height: 6)
                        .offset(x: length / 2).rotationEffect(.degrees(135 + 270 * configuration.value))
                }
                if let label = configuration.currentValueLabel {
                    label
                } else {
                    configuration.label
                }
            }
            .frame(width: accessory ? 48 : 60, height: accessory ? 48 : 60)
        }
    }
}

@MainActor @preconcurrency public struct DefaultGaugeStyle: GaugeStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return GaugeAppearance(configuration: configuration, treatment: .linearCapacity, accessory: false)
    }
}

extension GaugeStyle where Self == DefaultGaugeStyle {
    public static var automatic: Self { return Self() }
}

@MainActor @preconcurrency public struct LinearCapacityGaugeStyle: GaugeStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return GaugeAppearance(configuration: configuration, treatment: .linearCapacity, accessory: false)
    }
}

extension GaugeStyle where Self == LinearCapacityGaugeStyle {
    public static var linearCapacity: Self { return Self() }
}

@MainActor @preconcurrency public struct AccessoryLinearGaugeStyle: GaugeStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return GaugeAppearance(configuration: configuration, treatment: .linearMarker, accessory: true)
    }
}

extension GaugeStyle where Self == AccessoryLinearGaugeStyle {
    public static var accessoryLinear: Self { return Self() }
}

@MainActor @preconcurrency public struct AccessoryLinearCapacityGaugeStyle: GaugeStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return GaugeAppearance(configuration: configuration, treatment: .linearCapacity, accessory: true)
    }
}

extension GaugeStyle where Self == AccessoryLinearCapacityGaugeStyle {
    public static var accessoryLinearCapacity: Self { return Self() }
}

@MainActor @preconcurrency public struct AccessoryCircularGaugeStyle: GaugeStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return GaugeAppearance(configuration: configuration, treatment: .circularMarker, accessory: true)
    }
}

extension GaugeStyle where Self == AccessoryCircularGaugeStyle {
    public static var accessoryCircular: Self { return Self() }
}

@MainActor @preconcurrency public struct AccessoryCircularCapacityGaugeStyle: GaugeStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return GaugeAppearance(configuration: configuration, treatment: .circularCapacity, accessory: true)
    }
}

extension GaugeStyle where Self == AccessoryCircularCapacityGaugeStyle {
    public static var accessoryCircularCapacity: Self { return Self() }
}

nonisolated public struct CircularGaugeStyle: GaugeStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return GaugeAppearance(configuration: configuration, treatment: .circularMarker, accessory: false)
    }
}

extension GaugeStyle where Self == CircularGaugeStyle {
    public static var circular: Self { return Self() }
}

nonisolated public struct LinearGaugeStyle: GaugeStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return GaugeAppearance(configuration: configuration, treatment: .linearMarker, accessory: false)
    }
}

extension GaugeStyle where Self == LinearGaugeStyle {
    public static var linear: Self { return Self() }
}
