// Plots of functions: a line or a filled area that is computed where the chart needs it.
//
// Used by programs as LinePlot and AreaPlot of a closure; the layout calls the closure.
// Uses the plot types of area_line_plots.swift.
//
// Main parts, in order: what a mark keeps of a function, the two contents, the initialisers.

import Foundation
import SwiftUI

/// A function still to be asked for its values.
struct FunctionPlot {
    enum Form {
        case value(@Sendable (Double) -> Double)
        case band(@Sendable (Double) -> (yStart: Double, yEnd: Double))
        case path(@Sendable (Double) -> (x: Double, y: Double))
    }
    var form: Form
    var domain: ClosedRange<Double>?
    var xLabel: Text
    var yLabel: Text
}

private func functionRecord(_ kind: MarkKind, _ function: FunctionPlot) -> MarkRecord {
    var record = MarkRecord(kind)
    record.function = function
    record.stacking = .unstacked
    return record
}

/// The line of a function.
public struct FunctionLinePlotContent: ChartContent {
    public typealias Body = Never
    let record: MarkRecord

    nonisolated init(record: MarkRecord) { self.record = record }

    public static func _collectChartContent(
        content: FunctionLinePlotContent, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: [content.record])
    }
}
extension FunctionLinePlotContent: @unchecked Sendable {}

/// The area of a function.
public struct FunctionAreaPlotContent: ChartContent {
    public typealias Body = Never
    let record: MarkRecord

    nonisolated init(record: MarkRecord) { self.record = record }

    public static func _collectChartContent(
        content: FunctionAreaPlotContent, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: [content.record])
    }
}
extension FunctionAreaPlotContent: @unchecked Sendable {}

extension LinePlot where Content == FunctionLinePlotContent {
    public init(
        x: Text, y: Text, domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> Double
    ) {
        content = FunctionLinePlotContent(record: functionRecord(
            .line, FunctionPlot(form: .value(function), domain: domain, xLabel: x, yLabel: y)))
    }

    public init(
        x: LocalizedStringKey, y: LocalizedStringKey, domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> Double
    ) {
        self.init(x: Text(x), y: Text(y), domain: domain, function: function)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public init(
        x: LocalizedStringResource, y: LocalizedStringResource, domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> Double
    ) {
        self.init(x: Text(x), y: Text(y), domain: domain, function: function)
    }

    @_disfavoredOverload
    public init<S1: StringProtocol, S2: StringProtocol>(
        x: S1, y: S2, domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> Double
    ) {
        self.init(x: Text(x), y: Text(y), domain: domain, function: function)
    }

    public init(
        x: Text, y: Text, t: Text, domain: ClosedRange<Double>,
        function: @escaping @Sendable (Double) -> (x: Double, y: Double)
    ) {
        content = FunctionLinePlotContent(record: functionRecord(
            .line, FunctionPlot(form: .path(function), domain: domain, xLabel: x, yLabel: y)))
    }

    public init(
        x: LocalizedStringKey, y: LocalizedStringKey, t: LocalizedStringKey, domain: ClosedRange<Double>,
        function: @escaping @Sendable (Double) -> (x: Double, y: Double)
    ) {
        self.init(x: Text(x), y: Text(y), t: Text(t), domain: domain, function: function)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public init(
        x: LocalizedStringResource, y: LocalizedStringResource, t: LocalizedStringResource,
        domain: ClosedRange<Double>, function: @escaping @Sendable (Double) -> (x: Double, y: Double)
    ) {
        self.init(x: Text(x), y: Text(y), t: Text(t), domain: domain, function: function)
    }

    @_disfavoredOverload
    public init<S1: StringProtocol, S2: StringProtocol, S3: StringProtocol>(
        x: S1, y: S2, t: S3, domain: ClosedRange<Double>,
        function: @escaping @Sendable (Double) -> (x: Double, y: Double)
    ) {
        self.init(x: Text(x), y: Text(y), t: Text(t), domain: domain, function: function)
    }
}

extension AreaPlot where Content == FunctionAreaPlotContent {
    public init(
        x: Text, yStart: Text, yEnd: Text, domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> (yStart: Double, yEnd: Double)
    ) {
        content = FunctionAreaPlotContent(record: functionRecord(
            .area, FunctionPlot(form: .band(function), domain: domain, xLabel: x, yLabel: yStart)))
    }

    public init(
        x: LocalizedStringKey, yStart: LocalizedStringKey, yEnd: LocalizedStringKey,
        domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> (yStart: Double, yEnd: Double)
    ) {
        self.init(x: Text(x), yStart: Text(yStart), yEnd: Text(yEnd), domain: domain, function: function)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public init(
        x: LocalizedStringResource, yStart: LocalizedStringResource, yEnd: LocalizedStringResource,
        domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> (yStart: Double, yEnd: Double)
    ) {
        self.init(x: Text(x), yStart: Text(yStart), yEnd: Text(yEnd), domain: domain, function: function)
    }

    @_disfavoredOverload
    public init<S1: StringProtocol, S2: StringProtocol, S3: StringProtocol>(
        x: S1, yStart: S2, yEnd: S3, domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> (yStart: Double, yEnd: Double)
    ) {
        self.init(x: Text(x), yStart: Text(yStart), yEnd: Text(yEnd), domain: domain, function: function)
    }

    public init(
        x: Text, y: Text, domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> Double
    ) {
        content = FunctionAreaPlotContent(record: functionRecord(
            .area, FunctionPlot(form: .value(function), domain: domain, xLabel: x, yLabel: y)))
    }

    public init(
        x: LocalizedStringKey, y: LocalizedStringKey, domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> Double
    ) {
        self.init(x: Text(x), y: Text(y), domain: domain, function: function)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public init(
        x: LocalizedStringResource, y: LocalizedStringResource, domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> Double
    ) {
        self.init(x: Text(x), y: Text(y), domain: domain, function: function)
    }

    @_disfavoredOverload
    public init<S1: StringProtocol, S2: StringProtocol>(
        x: S1, y: S2, domain: ClosedRange<Double>? = nil,
        function: @escaping @Sendable (Double) -> Double
    ) {
        self.init(x: Text(x), y: Text(y), domain: domain, function: function)
    }
}
