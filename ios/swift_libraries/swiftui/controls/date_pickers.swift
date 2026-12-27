// Edits one date or time using the installed date picker style.
//
// Used by DatePicker and custom date picker styles.
// Uses UIDatePicker for the date controls and the environment for calendar settings.
//
// Main parts, in order: picker values, style selection, and UIKit placement.

import CoreGraphics
import Foundation
import UIKit

public struct DatePickerComponents: OptionSet, Sendable {
    public let rawValue: UInt
    public init(rawValue: UInt) { self.rawValue = rawValue }
    public static let hourAndMinute = Self(rawValue: 1)
    public static let date = Self(rawValue: 2)
}

nonisolated public struct DatePicker<Label: View>: View {
    public typealias Components = DatePickerComponents
    let title: Label
    let selection: Binding<Date>
    let minimum: Date?
    let maximum: Date?
    let components: Components

    fileprivate init(selection: Binding<Date>, minimum: Date?, maximum: Date?, components: Components, title: Label) {
        (self.selection, self.minimum, self.maximum, self.components, self.title)
            = (selection, minimum, maximum, components, title)
    }

    nonisolated public var body: some View { return StyledDatePicker(picker: self) }
}

extension DatePicker {

    nonisolated public init(
        selection: Binding<Date>, displayedComponents: Components = [.hourAndMinute, .date],
        @ViewBuilder label: () -> Label
    ) {
        self.init(selection: selection, minimum: nil, maximum: nil,
                  components: displayedComponents, title: label())
    }

    nonisolated public init(
        selection: Binding<Date>, in range: ClosedRange<Date>,
        displayedComponents: Components = [.hourAndMinute, .date],
        @ViewBuilder label: () -> Label
    ) {
        self.init(selection: selection, minimum: range.lowerBound, maximum: range.upperBound,
                  components: displayedComponents, title: label())
    }

    nonisolated public init(
        selection: Binding<Date>, in range: PartialRangeFrom<Date>,
        displayedComponents: Components = [.hourAndMinute, .date],
        @ViewBuilder label: () -> Label
    ) {
        self.init(selection: selection, minimum: range.lowerBound, maximum: nil,
                  components: displayedComponents, title: label())
    }

    nonisolated public init(
        selection: Binding<Date>, in range: PartialRangeThrough<Date>,
        displayedComponents: Components = [.hourAndMinute, .date],
        @ViewBuilder label: () -> Label
    ) {
        self.init(selection: selection, minimum: nil, maximum: range.upperBound,
                  components: displayedComponents, title: label())
    }
}

extension DatePicker where Label == Text {

    nonisolated public init(
        _ title: LocalizedStringKey, selection: Binding<Date>,
        displayedComponents: Components = [.hourAndMinute, .date]
    ) {
        self.init(selection: selection, minimum: nil, maximum: nil,
                  components: displayedComponents, title: Text(title))
    }

    nonisolated public init(
        _ title: LocalizedStringKey, selection: Binding<Date>, in range: ClosedRange<Date>,
        displayedComponents: Components = [.hourAndMinute, .date]
    ) {
        self.init(selection: selection, minimum: range.lowerBound, maximum: range.upperBound,
                  components: displayedComponents, title: Text(title))
    }

    nonisolated public init(
        _ title: LocalizedStringKey, selection: Binding<Date>, in range: PartialRangeFrom<Date>,
        displayedComponents: Components = [.hourAndMinute, .date]
    ) {
        self.init(selection: selection, minimum: range.lowerBound, maximum: nil,
                  components: displayedComponents, title: Text(title))
    }

    nonisolated public init(
        _ title: LocalizedStringKey, selection: Binding<Date>, in range: PartialRangeThrough<Date>,
        displayedComponents: Components = [.hourAndMinute, .date]
    ) {
        self.init(selection: selection, minimum: nil, maximum: range.upperBound,
                  components: displayedComponents, title: Text(title))
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, selection: Binding<Date>,
        displayedComponents: Components = [.hourAndMinute, .date]
    ) {
        self.init(selection: selection, minimum: nil, maximum: nil,
                  components: displayedComponents, title: Text(title))
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, selection: Binding<Date>, in range: ClosedRange<Date>,
        displayedComponents: Components = [.hourAndMinute, .date]
    ) {
        self.init(selection: selection, minimum: range.lowerBound, maximum: range.upperBound,
                  components: displayedComponents, title: Text(title))
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, selection: Binding<Date>, in range: PartialRangeFrom<Date>,
        displayedComponents: Components = [.hourAndMinute, .date]
    ) {
        self.init(selection: selection, minimum: range.lowerBound, maximum: nil,
                  components: displayedComponents, title: Text(title))
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, selection: Binding<Date>, in range: PartialRangeThrough<Date>,
        displayedComponents: Components = [.hourAndMinute, .date]
    ) {
        self.init(selection: selection, minimum: nil, maximum: range.upperBound,
                  components: displayedComponents, title: Text(title))
    }
}

@preconcurrency @MainActor public protocol DatePickerStyle {
    associatedtype Body: View
    associatedtype _Body: View = EmptyView
    typealias Configuration = DatePickerStyleConfiguration
    typealias _Label = _DatePickerStyleLabel
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
    @ViewBuilder func _body(configuration: DatePicker<_Label>) -> _Body
}

extension DatePickerStyle where _Body == EmptyView {
    public func _body(configuration: DatePicker<_Label>) -> EmptyView { return EmptyView() }
}

nonisolated public struct _DatePickerStyleLabel: View {
    public typealias Body = Never
    let content: AnyView
    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return make(view.value.content, "date label", inputs)
    }
}

public struct DatePickerStyleConfiguration {
    @MainActor @preconcurrency public struct Label: View {
        public typealias Body = Never
        let content: AnyView
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "date label", inputs) }
        }
    }

    public let label: Label
    @Binding public var selection: Date
    public var minimumDate: Date?
    public var maximumDate: Date?
    public var displayedComponents: DatePickerComponents
}

private struct DatePickerStyleSetting: EnvironmentKey {
    static let defaultValue: (@MainActor (DatePickerStyleConfiguration) -> AnyView)? = nil
}

private extension EnvironmentValues {
    var installedDatePickerStyle: (@MainActor (DatePickerStyleConfiguration) -> AnyView)? {
        get { self[DatePickerStyleSetting.self] }
        set { self[DatePickerStyleSetting.self] = newValue }
    }
}

extension View {
    nonisolated public func datePickerStyle<Style: DatePickerStyle>(_ style: Style) -> some View {
        return environment(\.installedDatePickerStyle, { AnyView(style.makeBody(configuration: $0)) })
    }
}

private struct StyledDatePicker<Label: View>: View {
    let picker: DatePicker<Label>
    @Environment(\.installedDatePickerStyle) private var style

    var body: some View {
        let configuration = DatePickerStyleConfiguration(
            label: .init(content: AnyView(picker.title)), selection: picker.selection, minimumDate: picker.minimum,
            maximumDate: picker.maximum, displayedComponents: picker.components)
        if let style {
            style(configuration).environment(\.installedDatePickerStyle, nil)
        } else {
            CompactDatePickerStyle().makeBody(configuration: configuration)
        }
    }
}

@MainActor @preconcurrency public struct DefaultDatePickerStyle: DatePickerStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return DatePickerRow(configuration: configuration, appearance: .compact)
    }
}

extension DatePickerStyle where Self == DefaultDatePickerStyle {
    public static var automatic: Self { return Self() }
}

nonisolated public struct CompactDatePickerStyle: DatePickerStyle {
    nonisolated public init() {}
    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return DatePickerRow(configuration: configuration, appearance: .compact)
    }
}

extension DatePickerStyle where Self == CompactDatePickerStyle {
    nonisolated public static var compact: Self { return Self() }
}

nonisolated public struct GraphicalDatePickerStyle: DatePickerStyle {
    nonisolated public init() {}
    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return DatePickerRow(configuration: configuration, appearance: .inline)
    }
}

extension DatePickerStyle where Self == GraphicalDatePickerStyle {
    nonisolated public static var graphical: Self { return Self() }
}

@MainActor @preconcurrency public struct WheelDatePickerStyle: DatePickerStyle {
    public init() {}
    public func makeBody(configuration: Configuration) -> some View {
        return DatePickerRow(configuration: configuration, appearance: .wheels)
    }
}

extension DatePickerStyle where Self == WheelDatePickerStyle {
    public static var wheel: Self { return Self() }
}

private struct DatePickerRow: View {
    let configuration: DatePickerStyleConfiguration
    let appearance: UIDatePickerStyle
    @Environment(\.controlLabelsHidden) private var hidesLabel

    var body: some View {
        if appearance == .compact {
            HStack {
                if !hidesLabel {
                    configuration.label
                    Spacer(minLength: 8)
                }
                NativeDatePicker(configuration: configuration, appearance: appearance)
            }
        } else {
            VStack(alignment: .leading) {
                if !hidesLabel { configuration.label }
                NativeDatePicker(configuration: configuration, appearance: appearance)
            }
        }
    }
}

private struct NativeDatePicker: View {
    let configuration: DatePickerStyleConfiguration
    let appearance: UIDatePickerStyle
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let requested = view.value
            let configuration = requested.configuration
            let node = inputs.node
            let picker = node.kept["date picker"] as? UIDatePicker ?? UIDatePicker(frame: .zero)
            node.kept["date picker"] = picker
            let date = configuration.displayedComponents.contains(.date)
            let time = configuration.displayedComponents.contains(.hourAndMinute)
            picker.datePickerMode = date ? (time ? .dateAndTime : .date) : .time
            picker.preferredDatePickerStyle = requested.appearance
            picker.calendar = inputs.environment.calendar
            picker.locale = inputs.environment.locale
            picker.timeZone = inputs.environment.timeZone
            picker.minimumDate = configuration.minimumDate
            picker.maximumDate = configuration.maximumDate
            picker.date = node.reading { configuration.selection }
            picker.tintColor = inputs.environment.controlTint
            picker.isEnabled = inputs.environment.isEnabled
            ControlEvents.attach(to: picker, in: node).change = { [weak picker] _ in
                if let picker { configuration.selection = picker.date }
            }
            let item = Item.showing(picker, inputs) { offer in
                let ideal = picker.intrinsicContentSize
                if requested.appearance == .compact {
                    return CGSize(width: ideal.width > 0 ? ideal.width : 100,
                                  height: ideal.height > 0 ? ideal.height : 34)
                }
                let width = offer.width ?? (ideal.width > 0 ? ideal.width : 320)
                let height = ideal.height > 0 ? ideal.height : requested.appearance == .wheels ? 216 : 340
                return CGSize(width: width, height: height)
            }
            return _ViewOutputs(items: { [item] })
        }
    }
}
