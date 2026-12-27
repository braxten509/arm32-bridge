// Edits several calendar days or a single color.
//
// Used by MultiDatePicker and ColorPicker.
// Uses UIKit calendar selection and the UIKit color well.
//
// Main parts, in order: date selection, calendar events, and color selection.

import CoreGraphics
import Foundation
import UIKit

nonisolated public struct MultiDatePicker<Label: View>: View {
    let title: Label
    let selection: Binding<Set<DateComponents>>
    let lower: Date?
    let upper: Date?

    private init(selection: Binding<Set<DateComponents>>, lower: Date?, upper: Date?, title: Label) {
        (self.title, self.selection, self.lower, self.upper) = (title, selection, lower, upper)
    }

    nonisolated public var body: some View {
        return MultiDateRow(title: title, selection: selection, lower: lower, upper: upper)
    }
}

extension MultiDatePicker {

    nonisolated public init(
        selection: Binding<Set<DateComponents>>,
        @ViewBuilder label: () -> Label
    ) {
        self.init(selection: selection, lower: nil, upper: nil, title: label())
    }

    nonisolated public init(
        selection: Binding<Set<DateComponents>>, in bounds: Range<Date>,
        @ViewBuilder label: () -> Label
    ) {
        self.init(selection: selection, lower: bounds.lowerBound, upper: bounds.upperBound, title: label())
    }

    nonisolated public init(
        selection: Binding<Set<DateComponents>>, in bounds: PartialRangeFrom<Date>,
        @ViewBuilder label: () -> Label
    ) {
        self.init(selection: selection, lower: bounds.lowerBound, upper: nil, title: label())
    }

    nonisolated public init(
        selection: Binding<Set<DateComponents>>, in bounds: PartialRangeUpTo<Date>,
        @ViewBuilder label: () -> Label
    ) {
        self.init(selection: selection, lower: nil, upper: bounds.upperBound, title: label())
    }
}

extension MultiDatePicker where Label == Text {

    nonisolated public init(
        _ title: LocalizedStringKey, selection: Binding<Set<DateComponents>>
    ) {
        self.init(selection: selection, lower: nil, upper: nil, title: Text(title))
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, selection: Binding<Set<DateComponents>>
    ) {
        self.init(selection: selection, lower: nil, upper: nil, title: Text(title))
    }

    nonisolated public init(
        _ title: LocalizedStringKey, selection: Binding<Set<DateComponents>>, in bounds: Range<Date>
    ) {
        self.init(selection: selection, lower: bounds.lowerBound, upper: bounds.upperBound, title: Text(title))
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, selection: Binding<Set<DateComponents>>, in bounds: Range<Date>
    ) {
        self.init(selection: selection, lower: bounds.lowerBound, upper: bounds.upperBound, title: Text(title))
    }

    nonisolated public init(
        _ title: LocalizedStringKey, selection: Binding<Set<DateComponents>>, in bounds: PartialRangeFrom<Date>
    ) {
        self.init(selection: selection, lower: bounds.lowerBound, upper: nil, title: Text(title))
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, selection: Binding<Set<DateComponents>>, in bounds: PartialRangeFrom<Date>
    ) {
        self.init(selection: selection, lower: bounds.lowerBound, upper: nil, title: Text(title))
    }

    nonisolated public init(
        _ title: LocalizedStringKey, selection: Binding<Set<DateComponents>>, in bounds: PartialRangeUpTo<Date>
    ) {
        self.init(selection: selection, lower: nil, upper: bounds.upperBound, title: Text(title))
    }

    @_disfavoredOverload
    nonisolated public init<Title: StringProtocol>(
        _ title: Title, selection: Binding<Set<DateComponents>>, in bounds: PartialRangeUpTo<Date>
    ) {
        self.init(selection: selection, lower: nil, upper: bounds.upperBound, title: Text(title))
    }
}

private struct MultiDateRow<Label: View>: View {
    let title: Label
    let selection: Binding<Set<DateComponents>>
    let lower: Date?
    let upper: Date?
    @Environment(\.controlLabelsHidden) private var hidesLabel

    var body: some View {
        VStack(alignment: .leading) {
            if !hidesLabel { title }
            NativeCalendar(selection: selection, lower: lower, upper: upper)
        }
    }
}

@MainActor private final class CalendarSelection: NSObject, UICalendarSelectionMultiDateDelegate {
    var selection: Binding<Set<DateComponents>>?
    var available: (DateComponents) -> Bool = { _ in true }

    func multiDateSelection(_ selection: UICalendarSelectionMultiDate, canSelectDate dateComponents: DateComponents)
        -> Bool {
        return available(dateComponents)
    }

    func multiDateSelection(_ selection: UICalendarSelectionMultiDate, didSelectDate dateComponents: DateComponents) {
        self.selection?.wrappedValue.insert(dateComponents)
    }

    func multiDateSelection(_ selection: UICalendarSelectionMultiDate, didDeselectDate dateComponents: DateComponents) {
        self.selection?.wrappedValue.remove(dateComponents)
    }
}

private struct NativeCalendar: View {
    let selection: Binding<Set<DateComponents>>
    let lower: Date?
    let upper: Date?
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let model = view.value
            let node = inputs.node
            let calendar = node.kept["calendar"] as? UICalendarView ?? UICalendarView(frame: .zero)
            let delegate = node.kept["calendar selection"] as? CalendarSelection ?? CalendarSelection()
            node.kept["calendar"] = calendar
            node.kept["calendar selection"] = delegate
            var settings = inputs.environment.calendar
            settings.timeZone = inputs.environment.timeZone
            calendar.calendar = settings
            calendar.locale = inputs.environment.locale
            calendar.tintColor = inputs.environment.controlTint
            calendar.isUserInteractionEnabled = inputs.environment.isEnabled
            delegate.selection = model.selection
            delegate.available = { components in
                guard let date = settings.date(from: components) else { return false }
                if let lower = model.lower, date < settings.startOfDay(for: lower) { return false }
                if let upper = model.upper, date >= upper { return false }
                return true
            }
            let start = model.lower ?? .distantPast
            let end = model.upper ?? .distantFuture
            if start <= end { calendar.availableDateRange = DateInterval(start: start, end: end) }
            let selection = calendar.selectionBehavior as? UICalendarSelectionMultiDate
                ?? UICalendarSelectionMultiDate(delegate: delegate)
            if calendar.selectionBehavior !== selection { calendar.selectionBehavior = selection }
            let dates = node.reading { model.selection.wrappedValue }
            if Set(selection.selectedDates) != dates { selection.setSelectedDates(Array(dates), animated: false) }
            let item = Item.showing(calendar, inputs) { offer in
                let width = offer.width ?? 320
                let fitted = calendar.sizeThatFits(CGSize(width: width, height: 360))
                return CGSize(width: width, height: fitted.height > 0 ? fitted.height : 320)
            }
            return _ViewOutputs(items: { [item] })
        }
    }
}

nonisolated public struct ColorPicker<Label: View>: View {
    let title: Label
    let value: ColorWellValue
    let supportsOpacity: Bool

    nonisolated public init(selection: Binding<Color>, supportsOpacity: Bool = true, @ViewBuilder label: () -> Label) {
        (title, value, self.supportsOpacity) = (label(), .swift(selection), supportsOpacity)
    }

    nonisolated public init(
        selection: Binding<CGColor>, supportsOpacity: Bool = true, @ViewBuilder label: () -> Label
    ) {
        (title, value, self.supportsOpacity) = (label(), .graphics(selection), supportsOpacity)
    }

    nonisolated public var body: some View {
        return ColorWellRow(title: title, value: value, supportsOpacity: supportsOpacity)
    }
}

extension ColorPicker where Label == Text {
    nonisolated public init(_ title: LocalizedStringKey, selection: Binding<Color>, supportsOpacity: Bool = true) {
        self.init(selection: selection, supportsOpacity: supportsOpacity) { Text(title) }
    }

    nonisolated public init(_ title: LocalizedStringKey, selection: Binding<CGColor>, supportsOpacity: Bool = true) {
        self.init(selection: selection, supportsOpacity: supportsOpacity) { Text(title) }
    }

    @_disfavoredOverload nonisolated public init<Title: StringProtocol>(
        _ title: Title, selection: Binding<Color>, supportsOpacity: Bool = true
    ) {
        self.init(selection: selection, supportsOpacity: supportsOpacity) { Text(title) }
    }

    @_disfavoredOverload nonisolated public init<Title: StringProtocol>(
        _ title: Title, selection: Binding<CGColor>, supportsOpacity: Bool = true
    ) {
        self.init(selection: selection, supportsOpacity: supportsOpacity) { Text(title) }
    }
}

enum ColorWellValue {
    case swift(Binding<Color>)
    case graphics(Binding<CGColor>)

    func color(in environment: EnvironmentValues) -> UIColor {
        switch self {
        case let .swift(binding): return binding.wrappedValue.resolve(in: environment).uiColor
        case let .graphics(binding): return UIColor(cgColor: binding.wrappedValue)
        }
    }

    func apply(_ color: UIColor) {
        switch self {
        case let .swift(binding): binding.wrappedValue = Color(uiColor: color)
        case let .graphics(binding): binding.wrappedValue = color.cgColor
        }
    }
}

private struct ColorWellRow<Label: View>: View {
    let title: Label
    let value: ColorWellValue
    let supportsOpacity: Bool
    @Environment(\.controlLabelsHidden) private var hidesLabel

    var body: some View {
        HStack {
            if !hidesLabel {
                title
                Spacer(minLength: 8)
            }
            NativeColorWell(value: value, supportsOpacity: supportsOpacity, title: title as? Text)
        }
    }
}

private struct NativeColorWell: View {
    let value: ColorWellValue
    let supportsOpacity: Bool
    let title: Text?
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let model = view.value
            let node = inputs.node
            let well = node.kept["color well"] as? UIColorWell ?? UIColorWell(frame: .zero)
            node.kept["color well"] = well
            well.title = model.title?._resolveText(in: inputs.environment)
            well.supportsAlpha = model.supportsOpacity
            well.selectedColor = node.reading { model.value.color(in: inputs.environment) }
            well.isEnabled = inputs.environment.isEnabled
            ControlEvents.attach(to: well, in: node).change = { [weak well] _ in
                guard let color = well?.selectedColor else { return }
                model.value.apply(model.supportsOpacity ? color : color.withAlphaComponent(1))
            }
            return _ViewOutputs(items: { [Item.showing(well, inputs) { _ in
                let ideal = well.intrinsicContentSize
                return CGSize(width: ideal.width > 0 ? ideal.width : 32, height: ideal.height > 0 ? ideal.height : 32)
            }] })
        }
    }
}
