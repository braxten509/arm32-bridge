// The vectorized plots of rules and sectors.
//
// Used by programs inside a chart's content, with whole collections at once.
// Uses MarkRecord of mark_record.swift and the projections of plottable_values.swift.
//
// Main parts, in order: RulePlot, SectorPlot.

import Foundation
import SwiftUI

/// Rules drawn from a whole collection.
public struct RulePlot<Content> {
    let content: Content
}

extension RulePlot: ChartContent where Content: ChartContent {
    public var body: some ChartContent { content }
}

extension RulePlot: VectorizedChartContent where Content: VectorizedChartContent {
    public typealias DataElement = Content.DataElement
}

extension RulePlot {
    public init<Data, X>(
        _ data: Data, xStart: PlottableProjection<RulePlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<RulePlot<Content>.DataElement, X>,
        y: PlottableProjection<RulePlot<Content>.DataElement, some Plottable>
    ) where Content == VectorizedRulePlotContent<Data>, Data: RandomAccessCollection, X: Plottable {
        content = VectorizedRulePlotContent(records: madeRecords(data, .rule) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
        })
    }

    public init<Data, Y>(
        _ data: Data, x: PlottableProjection<RulePlot<Content>.DataElement, some Plottable>,
        yStart: PlottableProjection<RulePlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<RulePlot<Content>.DataElement, Y>
    ) where Content == VectorizedRulePlotContent<Data>, Data: RandomAccessCollection, Y: Plottable {
        content = VectorizedRulePlotContent(records: madeRecords(data, .rule) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
        })
    }

}

extension RulePlot {
    public init<Data>(
        _ data: Data, xStart: CGFloat? = nil, xEnd: CGFloat? = nil,
        y: PlottableProjection<RulePlot<Content>.DataElement, some Plottable>
    ) where Content == VectorizedRulePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedRulePlotContent(records: madeRecords(data, .rule) { element, record in
            record.x = Spread(points: xStart, xEnd)
            record.y = Spread(y.resolve(element).channel)
        })
    }

    public init<Data, X>(
        _ data: Data, xStart: PlottableProjection<RulePlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<RulePlot<Content>.DataElement, X>, y: CGFloat? = nil
    ) where Content == VectorizedRulePlotContent<Data>, Data: RandomAccessCollection, X: Plottable {
        content = VectorizedRulePlotContent(records: madeRecords(data, .rule) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(points: y, nil)
        })
    }

    public init<Data>(
        _ data: Data, x: PlottableProjection<RulePlot<Content>.DataElement, some Plottable>, yStart: CGFloat? = nil,
        yEnd: CGFloat? = nil
    ) where Content == VectorizedRulePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedRulePlotContent(records: madeRecords(data, .rule) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(points: yStart, yEnd)
        })
    }

    public init<Data, Y>(
        _ data: Data, x: CGFloat? = nil, yStart: PlottableProjection<RulePlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<RulePlot<Content>.DataElement, Y>
    ) where Content == VectorizedRulePlotContent<Data>, Data: RandomAccessCollection, Y: Plottable {
        content = VectorizedRulePlotContent(records: madeRecords(data, .rule) { element, record in
            record.x = Spread(points: x, nil)
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
        })
    }

}

extension RulePlot {
    public init<Data>(
        _ data: Data, xStart: KeyPath<RulePlot<Content>.DataElement, CGFloat>,
        xEnd: KeyPath<RulePlot<Content>.DataElement, CGFloat>,
        y: PlottableProjection<RulePlot<Content>.DataElement, some Plottable>
    ) where Content == VectorizedRulePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedRulePlotContent(records: madeRecords(data, .rule) { element, record in
            record.x = Spread(points: element[keyPath: xStart], element[keyPath: xEnd])
            record.y = Spread(y.resolve(element).channel)
        })
    }

    public init<Data, X>(
        _ data: Data, xStart: PlottableProjection<RulePlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<RulePlot<Content>.DataElement, X>,
        y: KeyPath<RulePlot<Content>.DataElement, CGFloat>
    ) where Content == VectorizedRulePlotContent<Data>, Data: RandomAccessCollection, X: Plottable {
        content = VectorizedRulePlotContent(records: madeRecords(data, .rule) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(points: element[keyPath: y], nil)
        })
    }

    public init<Data>(
        _ data: Data, x: PlottableProjection<RulePlot<Content>.DataElement, some Plottable>,
        yStart: KeyPath<RulePlot<Content>.DataElement, CGFloat>,
        yEnd: KeyPath<RulePlot<Content>.DataElement, CGFloat>
    ) where Content == VectorizedRulePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedRulePlotContent(records: madeRecords(data, .rule) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(points: element[keyPath: yStart], element[keyPath: yEnd])
        })
    }

    public init<Data, Y>(
        _ data: Data, x: KeyPath<RulePlot<Content>.DataElement, CGFloat>,
        yStart: PlottableProjection<RulePlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<RulePlot<Content>.DataElement, Y>
    ) where Content == VectorizedRulePlotContent<Data>, Data: RandomAccessCollection, Y: Plottable {
        content = VectorizedRulePlotContent(records: madeRecords(data, .rule) { element, record in
            record.x = Spread(points: element[keyPath: x], nil)
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
        })
    }

}

/// The marks `RulePlot` makes of a collection.
public struct VectorizedRulePlotContent<Data: RandomAccessCollection>: VectorizedChartContent {
    public typealias DataElement = Data.Element
    let records: () -> [MarkRecord]

    nonisolated init(records: @escaping () -> [MarkRecord]) { self.records = records }

    public var body: some ChartContent { MarkList(records: records()) }
}
extension VectorizedRulePlotContent: @unchecked Sendable {}

/// Sectors drawn from a whole collection.
public struct SectorPlot<Content> {
    let content: Content
}

extension SectorPlot: ChartContent where Content: ChartContent {
    public var body: some ChartContent { content }
}

extension SectorPlot: VectorizedChartContent where Content: VectorizedChartContent {
    public typealias DataElement = Content.DataElement
}

extension SectorPlot {
    public init<Data>(
        _ data: Data, angle: PlottableProjection<SectorPlot<Content>.DataElement, some Plottable>,
        innerRadius: MarkDimensions<SectorPlot<Content>.DataElement> = .automatic,
        outerRadius: MarkDimensions<SectorPlot<Content>.DataElement> = .automatic, angularInset: CGFloat? = nil
    ) where Content == VectorizedSectorPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedSectorPlotContent(records: madeRecords(data, .sector) { element, record in
            record.angle = angle.resolve(element).channel
            record.innerRadius = innerRadius.resolve(element)
            record.outerRadius = outerRadius.resolve(element)
            record.angularInset = angularInset
        })
    }

    public init<Data>(
        _ data: Data, angle: PlottableProjection<SectorPlot<Content>.DataElement, some Plottable>,
        innerRadius: MarkDimensions<SectorPlot<Content>.DataElement> = .automatic,
        outerRadius: MarkDimensions<SectorPlot<Content>.DataElement> = .automatic,
        angularInset: KeyPath<SectorPlot<Content>.DataElement, CGFloat>
    ) where Content == VectorizedSectorPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedSectorPlotContent(records: madeRecords(data, .sector) { element, record in
            record.angle = angle.resolve(element).channel
            record.innerRadius = innerRadius.resolve(element)
            record.outerRadius = outerRadius.resolve(element)
            record.angularInset = element[keyPath: angularInset]
        })
    }

}

/// The marks `SectorPlot` makes of a collection.
public struct VectorizedSectorPlotContent<Data: RandomAccessCollection>: VectorizedChartContent {
    public typealias DataElement = Data.Element
    let records: () -> [MarkRecord]

    nonisolated init(records: @escaping () -> [MarkRecord]) { self.records = records }

    public var body: some ChartContent { MarkList(records: records()) }
}
extension VectorizedSectorPlotContent: @unchecked Sendable {}
