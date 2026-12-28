// The vectorized plots of areas and lines.
//
// Used by programs inside a chart's content, with whole collections at once.
// Uses MarkRecord of mark_record.swift and the projections of plottable_values.swift.
//
// Main parts, in order: the maker of records, AreaPlot, LinePlot.

import Foundation
import SwiftUI

/// One record for each element of a collection, made when the chart asks.
func madeRecords<Data: RandomAccessCollection>(
    _ data: Data, _ kind: MarkKind, _ fill: @escaping (Data.Element, inout MarkRecord) -> Void
) -> () -> [MarkRecord] {
    return {
        data.map { element in
            var record = MarkRecord(kind)
            record.element = element
            fill(element, &record)
            return record
        }
    }
}

/// A filled area drawn from a whole collection, or between two functions.
public struct AreaPlot<Content> {
    let content: Content
}

extension AreaPlot: ChartContent where Content: ChartContent {
    public var body: some ChartContent { content }
}

extension AreaPlot: VectorizedChartContent where Content: VectorizedChartContent {
    public typealias DataElement = Content.DataElement
}

extension AreaPlot {
    public init<Data>(
        _ data: Data, x: PlottableProjection<AreaPlot<Content>.DataElement, some Plottable>,
        y: PlottableProjection<AreaPlot<Content>.DataElement, some Plottable>,
        stacking: MarkStackingMethod = .standard
    ) where Content == VectorizedAreaPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedAreaPlotContent(records: madeRecords(data, .area) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
            record.stacking = stacking
        })
    }

    public init<Data, X>(
        _ data: Data, xStart: PlottableProjection<AreaPlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<AreaPlot<Content>.DataElement, X>,
        y: PlottableProjection<AreaPlot<Content>.DataElement, some Plottable>
    ) where Content == VectorizedAreaPlotContent<Data>, Data: RandomAccessCollection, X: Plottable {
        content = VectorizedAreaPlotContent(records: madeRecords(data, .area) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
            record.stacking = .unstacked
        })
    }

    public init<Data, Y>(
        _ data: Data, x: PlottableProjection<AreaPlot<Content>.DataElement, some Plottable>,
        yStart: PlottableProjection<AreaPlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<AreaPlot<Content>.DataElement, Y>
    ) where Content == VectorizedAreaPlotContent<Data>, Data: RandomAccessCollection, Y: Plottable {
        content = VectorizedAreaPlotContent(records: madeRecords(data, .area) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
            record.stacking = .unstacked
        })
    }

    public init<Data>(
        _ data: Data, x: PlottableProjection<AreaPlot<Content>.DataElement, some Plottable>,
        y: PlottableProjection<AreaPlot<Content>.DataElement, some Plottable>,
        series: PlottableProjection<AreaPlot<Content>.DataElement, some Plottable>,
        stacking: MarkStackingMethod = .standard
    ) where Content == VectorizedAreaPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedAreaPlotContent(records: madeRecords(data, .area) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
            record.series = series.resolve(element).channel.value
            record.stacking = stacking
        })
    }

    public init<Data, X>(
        _ data: Data, xStart: PlottableProjection<AreaPlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<AreaPlot<Content>.DataElement, X>,
        y: PlottableProjection<AreaPlot<Content>.DataElement, some Plottable>,
        series: PlottableProjection<AreaPlot<Content>.DataElement, some Plottable>
    ) where Content == VectorizedAreaPlotContent<Data>, Data: RandomAccessCollection, X: Plottable {
        content = VectorizedAreaPlotContent(records: madeRecords(data, .area) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
            record.series = series.resolve(element).channel.value
            record.stacking = .unstacked
        })
    }

    public init<Data, Y>(
        _ data: Data, x: PlottableProjection<AreaPlot<Content>.DataElement, some Plottable>,
        yStart: PlottableProjection<AreaPlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<AreaPlot<Content>.DataElement, Y>,
        series: PlottableProjection<AreaPlot<Content>.DataElement, some Plottable>
    ) where Content == VectorizedAreaPlotContent<Data>, Data: RandomAccessCollection, Y: Plottable {
        content = VectorizedAreaPlotContent(records: madeRecords(data, .area) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
            record.series = series.resolve(element).channel.value
            record.stacking = .unstacked
        })
    }

}

/// The marks `AreaPlot` makes of a collection.
public struct VectorizedAreaPlotContent<Data: RandomAccessCollection>: VectorizedChartContent {
    public typealias DataElement = Data.Element
    let records: () -> [MarkRecord]

    nonisolated init(records: @escaping () -> [MarkRecord]) { self.records = records }

    public var body: some ChartContent { MarkList(records: records()) }
}
extension VectorizedAreaPlotContent: @unchecked Sendable {}

/// A line drawn from a whole collection, or of a function.
public struct LinePlot<Content> {
    let content: Content
}

extension LinePlot: ChartContent where Content: ChartContent {
    public var body: some ChartContent { content }
}

extension LinePlot: VectorizedChartContent where Content: VectorizedChartContent {
    public typealias DataElement = Content.DataElement
}

extension LinePlot {
    public init<Data>(
        _ data: Data, x: PlottableProjection<LinePlot<Content>.DataElement, some Plottable>,
        y: PlottableProjection<LinePlot<Content>.DataElement, some Plottable>
    ) where Content == VectorizedLinePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedLinePlotContent(records: madeRecords(data, .line) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
        })
    }

    public init<Data>(
        _ data: Data, x: PlottableProjection<LinePlot<Content>.DataElement, some Plottable>,
        y: PlottableProjection<LinePlot<Content>.DataElement, some Plottable>,
        series: PlottableProjection<LinePlot<Content>.DataElement, some Plottable>
    ) where Content == VectorizedLinePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedLinePlotContent(records: madeRecords(data, .line) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
            record.series = series.resolve(element).channel.value
        })
    }

}

/// The marks `LinePlot` makes of a collection.
public struct VectorizedLinePlotContent<Data: RandomAccessCollection>: VectorizedChartContent {
    public typealias DataElement = Data.Element
    let records: () -> [MarkRecord]

    nonisolated init(records: @escaping () -> [MarkRecord]) { self.records = records }

    public var body: some ChartContent { MarkList(records: records()) }
}
extension VectorizedLinePlotContent: @unchecked Sendable {}
