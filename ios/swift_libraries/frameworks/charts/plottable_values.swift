// A labelled value given to a mark: a single value, a range, a stretch of the calendar, or a key path.
//
// Used by the initialisers and modifiers of the marks and of the vectorized plots.
// Uses the plain types of plottable.swift.
//
// Main parts, in order: PlottableValue and its ways of making, PlottableProjection.

import Foundation
import SwiftUI

/// A value of a mark together with what it means, which legends and spoken descriptions use.
public struct PlottableValue<Value: Plottable> {
    var label: Text
    var first: Value
    var second: Value?
    var unit: Calendar.Component?
    var calendar: Calendar?

    /// What the engine keeps of it.
    var channel: Channel {
        return Channel(label: label, value: plotValue(first), unit: unit, calendar: calendar,
                       isWhole: isWholeValue(Value.self), top: second.map { plotValue($0) })
    }
}

/// One side of a mark that comes from the program's data.
struct Channel {
    var label: Text
    var value: PlotValue
    var unit: Calendar.Component?
    var calendar: Calendar?
    var isWhole = false
    /// The other end, when the value was a range.
    var top: PlotValue?
}

extension PlottableValue {
    public static func value(_ labelKey: LocalizedStringKey, _ value: Value) -> PlottableValue<Value> {
        PlottableValue(label: Text(labelKey), first: value)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func value(_ labelResource: LocalizedStringResource, _ value: Value) -> PlottableValue<Value> {
        PlottableValue.value(Text(labelResource), value)
    }

    @_disfavoredOverload
    public static func value<S: StringProtocol>(_ label: S, _ value: Value) -> PlottableValue<Value> {
        PlottableValue(label: Text(label), first: value)
    }

    public static func value(_ label: Text, _ value: Value) -> PlottableValue<Value> {
        PlottableValue(label: label, first: value)
    }
}

extension PlottableValue {
    public static func value(
        _ labelKey: LocalizedStringKey, _ range: Range<Value>
    ) -> PlottableValue<Value> where Value: Comparable {
        PlottableValue(label: Text(labelKey), first: range.lowerBound, second: range.upperBound)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func value(
        _ labelResource: LocalizedStringResource, _ range: Range<Value>
    ) -> PlottableValue<Value> where Value: Comparable {
        PlottableValue.value(Text(labelResource), range)
    }

    @_disfavoredOverload
    public static func value<S: StringProtocol>(
        _ label: S, _ range: Range<Value>
    ) -> PlottableValue<Value> where Value: Comparable {
        PlottableValue(label: Text(label), first: range.lowerBound, second: range.upperBound)
    }

    public static func value(_ label: Text, _ range: Range<Value>) -> PlottableValue<Value> where Value: Comparable {
        PlottableValue(label: label, first: range.lowerBound, second: range.upperBound)
    }
}

extension PlottableValue {
    public static func value(
        _ labelKey: LocalizedStringKey, _ range: ChartBinRange<Value>
    ) -> PlottableValue<Value> where Value: Comparable {
        PlottableValue(label: Text(labelKey), first: range.lowerBound, second: range.upperBound)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func value(
        _ labelResource: LocalizedStringResource, _ range: ChartBinRange<Value>
    ) -> PlottableValue<Value> where Value: Comparable {
        PlottableValue.value(Text(labelResource), range.lowerBound ..< range.upperBound)
    }

    @_disfavoredOverload
    public static func value<S: StringProtocol>(
        _ label: S, _ range: ChartBinRange<Value>
    ) -> PlottableValue<Value> where Value: Comparable {
        PlottableValue(label: Text(label), first: range.lowerBound, second: range.upperBound)
    }

    public static func value(
        _ label: Text, _ range: ChartBinRange<Value>
    ) -> PlottableValue<Value> where Value: Comparable {
        PlottableValue(label: label, first: range.lowerBound, second: range.upperBound)
    }
}

extension PlottableValue {
    public static func value(
        _ labelKey: LocalizedStringKey, _ date: Date, unit: Calendar.Component, calendar: Calendar? = nil
    ) -> PlottableValue<Value> where Value == Date {
        PlottableValue(label: Text(labelKey), first: date, unit: unit, calendar: calendar)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func value(
        _ labelResource: LocalizedStringResource, _ date: Date, unit: Calendar.Component, calendar: Calendar? = nil
    ) -> PlottableValue<Value> where Value == Date {
        PlottableValue.value(Text(labelResource), date, unit: unit, calendar: calendar)
    }

    @_disfavoredOverload
    public static func value<S: StringProtocol>(
        _ label: S, _ date: Date, unit: Calendar.Component, calendar: Calendar? = nil
    ) -> PlottableValue<Value> where Value == Date {
        PlottableValue(label: Text(label), first: date, unit: unit, calendar: calendar)
    }

    public static func value(
        _ label: Text, _ date: Date, unit: Calendar.Component, calendar: Calendar? = nil
    ) -> PlottableValue<Value> where Value == Date {
        PlottableValue(label: label, first: date, unit: unit, calendar: calendar)
    }
}

/// Which value of each element of a collection a vectorized plot draws.
public struct PlottableProjection<DataElement, DataValue: Plottable> {
    let resolve: (DataElement) -> PlottableValue<DataValue>

    static func path(
        _ label: Text, _ path: KeyPath<DataElement, DataValue>, _ unit: Calendar.Component? = nil,
        _ calendar: Calendar? = nil
    ) -> Self {
        return Self(resolve: {
            PlottableValue(label: label, first: $0[keyPath: path], unit: unit, calendar: calendar)
        })
    }

    static func paths(
        _ label: Text, _ start: KeyPath<DataElement, DataValue>, _ end: KeyPath<DataElement, DataValue>
    ) -> Self {
        return Self(resolve: {
            PlottableValue(label: label, first: $0[keyPath: start], second: $0[keyPath: end])
        })
    }

    static func fixed(
        _ label: Text, _ first: DataValue, _ second: DataValue? = nil, _ unit: Calendar.Component? = nil,
        _ calendar: Calendar? = nil
    ) -> Self {
        return Self(resolve: { _ in
            PlottableValue(label: label, first: first, second: second, unit: unit, calendar: calendar)
        })
    }
}

extension PlottableProjection {
    public static func value(_ label: Text, _ value: KeyPath<DataElement, DataValue>) -> Self {
        path(label, value)
    }

    @_disfavoredOverload
    public static func value(_ label: some StringProtocol, _ value: KeyPath<DataElement, DataValue>) -> Self {
        path(Text(label), value)
    }

    public static func value(_ labelKey: LocalizedStringKey, _ value: KeyPath<DataElement, DataValue>) -> Self {
        path(Text(labelKey), value)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func value(
        _ labelResource: LocalizedStringResource, _ value: KeyPath<DataElement, DataValue>
    ) -> PlottableProjection<DataElement, DataValue> {
        PlottableProjection.value(Text(labelResource), value)
    }

    public static func value(
        _ label: Text, _ start: KeyPath<DataElement, DataValue>, _ end: KeyPath<DataElement, DataValue>
    ) -> Self where DataValue: Comparable {
        paths(label, start, end)
    }

    @_disfavoredOverload
    public static func value(
        _ label: some StringProtocol, _ start: KeyPath<DataElement, DataValue>,
        _ end: KeyPath<DataElement, DataValue>
    ) -> Self where DataValue: Comparable {
        paths(Text(label), start, end)
    }

    public static func value(
        _ labelKey: LocalizedStringKey, _ start: KeyPath<DataElement, DataValue>,
        _ end: KeyPath<DataElement, DataValue>
    ) -> Self where DataValue: Comparable {
        paths(Text(labelKey), start, end)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func value(
        _ labelResource: LocalizedStringResource, _ start: KeyPath<DataElement, DataValue>,
        _ end: KeyPath<DataElement, DataValue>
    ) -> PlottableProjection<DataElement, DataValue> where DataValue: Comparable {
        PlottableProjection.value(Text(labelResource), start, end)
    }
}

extension PlottableProjection where DataValue.PrimitivePlottable == Date {
    public static func value(
        _ label: Text, _ date: KeyPath<DataElement, DataValue>, unit: Calendar.Component, calendar: Calendar? = nil
    ) -> Self {
        path(label, date, unit, calendar)
    }

    @_disfavoredOverload
    public static func value(
        _ label: some StringProtocol, _ date: KeyPath<DataElement, DataValue>, unit: Calendar.Component,
        calendar: Calendar? = nil
    ) -> Self {
        path(Text(label), date, unit, calendar)
    }

    public static func value(
        _ labelKey: LocalizedStringKey, _ date: KeyPath<DataElement, DataValue>, unit: Calendar.Component,
        calendar: Calendar? = nil
    ) -> Self {
        path(Text(labelKey), date, unit, calendar)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func value(
        _ labelResource: LocalizedStringResource, _ date: KeyPath<DataElement, DataValue>, unit: Calendar.Component,
        calendar: Calendar? = nil
    ) -> PlottableProjection<DataElement, DataValue> {
        PlottableProjection.value(Text(labelResource), date, unit: unit, calendar: calendar)
    }
}

extension PlottableProjection {
    public static func value(_ label: Text, _ value: DataValue) -> Self { fixed(label, value) }

    @_disfavoredOverload
    public static func value(_ label: some StringProtocol, _ value: DataValue) -> Self { fixed(Text(label), value) }

    public static func value(_ labelKey: LocalizedStringKey, _ value: DataValue) -> Self {
        fixed(Text(labelKey), value)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func value(
        _ labelResource: LocalizedStringResource, _ value: DataValue
    ) -> PlottableProjection<DataElement, DataValue> {
        PlottableProjection.value(Text(labelResource), value)
    }

    public static func value(
        _ label: Text, _ start: DataValue, _ end: DataValue
    ) -> Self where DataValue: Comparable {
        fixed(label, start, end)
    }

    @_disfavoredOverload
    public static func value(
        _ label: some StringProtocol, _ start: DataValue, _ end: DataValue
    ) -> Self where DataValue: Comparable {
        fixed(Text(label), start, end)
    }

    public static func value(
        _ labelKey: LocalizedStringKey, _ start: DataValue, _ end: DataValue
    ) -> Self where DataValue: Comparable {
        fixed(Text(labelKey), start, end)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func value(
        _ labelResource: LocalizedStringResource, _ start: DataValue, _ end: DataValue
    ) -> PlottableProjection<DataElement, DataValue> where DataValue: Comparable {
        PlottableProjection.value(Text(labelResource), start, end)
    }
}

extension PlottableProjection where DataValue == Date {
    public static func value(
        _ label: Text, _ date: DataValue, unit: Calendar.Component, calendar: Calendar? = nil
    ) -> Self {
        fixed(label, date, nil, unit, calendar)
    }

    @_disfavoredOverload
    public static func value(
        _ label: some StringProtocol, _ date: DataValue, unit: Calendar.Component, calendar: Calendar? = nil
    ) -> Self {
        fixed(Text(label), date, nil, unit, calendar)
    }

    public static func value(
        _ labelKey: LocalizedStringKey, _ date: DataValue, unit: Calendar.Component, calendar: Calendar? = nil
    ) -> Self {
        fixed(Text(labelKey), date, nil, unit, calendar)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func value(
        _ labelResource: LocalizedStringResource, _ date: DataValue, unit: Calendar.Component,
        calendar: Calendar? = nil
    ) -> PlottableProjection<DataElement, DataValue> {
        PlottableProjection.value(Text(labelResource), date, unit: unit, calendar: calendar)
    }
}
