// The vectorized plots of bars and points.
//
// Used by programs inside a chart's content, with whole collections at once.
// Uses MarkRecord of mark_record.swift and the projections of plottable_values.swift.
//
// Main parts, in order: BarPlot, PointPlot.

import Foundation
import SwiftUI

/// Bars drawn from a whole collection.
public struct BarPlot<Content> {
    let content: Content
}

extension BarPlot: ChartContent where Content: ChartContent {
    public var body: some ChartContent { content }
}

extension BarPlot: VectorizedChartContent where Content: VectorizedChartContent {
    public typealias DataElement = Content.DataElement
}

extension BarPlot {
    public init<Data>(
        _ data: Data, x: PlottableProjection<BarPlot<Content>.DataElement, some Plottable>,
        y: PlottableProjection<BarPlot<Content>.DataElement, some Plottable>,
        width: MarkDimensions<BarPlot<Content>.DataElement> = .automatic,
        height: MarkDimensions<BarPlot<Content>.DataElement> = .automatic, stacking: MarkStackingMethod = .standard
    ) where Content == VectorizedBarPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedBarPlotContent(records: madeRecords(data, .bar) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
            record.width = width.resolve(element)
            record.height = height.resolve(element)
            record.stacking = stacking
        })
    }

    public init<Data, X>(
        _ data: Data, xStart: PlottableProjection<BarPlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<BarPlot<Content>.DataElement, X>,
        y: PlottableProjection<BarPlot<Content>.DataElement, some Plottable>,
        height: MarkDimensions<BarPlot<Content>.DataElement> = .automatic
    ) where Content == VectorizedBarPlotContent<Data>, Data: RandomAccessCollection, X: Plottable {
        content = VectorizedBarPlotContent(records: madeRecords(data, .bar) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
            record.height = height.resolve(element)
        })
    }

    public init<Data, Y>(
        _ data: Data, x: PlottableProjection<BarPlot<Content>.DataElement, some Plottable>,
        yStart: PlottableProjection<BarPlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<BarPlot<Content>.DataElement, Y>,
        width: MarkDimensions<BarPlot<Content>.DataElement> = .automatic
    ) where Content == VectorizedBarPlotContent<Data>, Data: RandomAccessCollection, Y: Plottable {
        content = VectorizedBarPlotContent(records: madeRecords(data, .bar) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
            record.width = width.resolve(element)
        })
    }

}

extension BarPlot {
    public init<Data>(
        _ data: Data, x: PlottableProjection<BarPlot<Content>.DataElement, some Plottable>, yStart: CGFloat? = nil,
        yEnd: CGFloat? = nil, width: MarkDimensions<BarPlot<Content>.DataElement> = .automatic,
        stacking: MarkStackingMethod = .standard
    ) where Content == VectorizedBarPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedBarPlotContent(records: madeRecords(data, .bar) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(points: yStart, yEnd)
            record.width = width.resolve(element)
            record.stacking = stacking
        })
    }

    public init<Data>(
        _ data: Data, xStart: CGFloat? = nil, xEnd: CGFloat? = nil,
        y: PlottableProjection<BarPlot<Content>.DataElement, some Plottable>,
        height: MarkDimensions<BarPlot<Content>.DataElement> = .automatic, stacking: MarkStackingMethod = .standard
    ) where Content == VectorizedBarPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedBarPlotContent(records: madeRecords(data, .bar) { element, record in
            record.x = Spread(points: xStart, xEnd)
            record.y = Spread(y.resolve(element).channel)
            record.height = height.resolve(element)
            record.stacking = stacking
        })
    }

    public init<Data, X>(
        _ data: Data, xStart: PlottableProjection<BarPlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<BarPlot<Content>.DataElement, X>, yStart: CGFloat? = nil, yEnd: CGFloat? = nil
    ) where Content == VectorizedBarPlotContent<Data>, Data: RandomAccessCollection, X: Plottable {
        content = VectorizedBarPlotContent(records: madeRecords(data, .bar) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(points: yStart, yEnd)
        })
    }

    public init<Data, Y>(
        _ data: Data, xStart: CGFloat? = nil, xEnd: CGFloat? = nil,
        yStart: PlottableProjection<BarPlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<BarPlot<Content>.DataElement, Y>
    ) where Content == VectorizedBarPlotContent<Data>, Data: RandomAccessCollection, Y: Plottable {
        content = VectorizedBarPlotContent(records: madeRecords(data, .bar) { element, record in
            record.x = Spread(points: xStart, xEnd)
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
        })
    }

}

extension BarPlot {
    public init<Data>(
        _ data: Data, x: PlottableProjection<BarPlot<Content>.DataElement, some Plottable>,
        yStart: KeyPath<BarPlot<Content>.DataElement, CGFloat>, yEnd: KeyPath<BarPlot<Content>.DataElement, CGFloat>,
        width: MarkDimensions<BarPlot<Content>.DataElement> = .automatic, stacking: MarkStackingMethod = .standard
    ) where Content == VectorizedBarPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedBarPlotContent(records: madeRecords(data, .bar) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(points: element[keyPath: yStart], element[keyPath: yEnd])
            record.width = width.resolve(element)
            record.stacking = stacking
        })
    }

    public init<Data>(
        _ data: Data, xStart: KeyPath<BarPlot<Content>.DataElement, CGFloat>,
        xEnd: KeyPath<BarPlot<Content>.DataElement, CGFloat>,
        y: PlottableProjection<BarPlot<Content>.DataElement, some Plottable>,
        height: MarkDimensions<BarPlot<Content>.DataElement> = .automatic, stacking: MarkStackingMethod = .standard
    ) where Content == VectorizedBarPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedBarPlotContent(records: madeRecords(data, .bar) { element, record in
            record.x = Spread(points: element[keyPath: xStart], element[keyPath: xEnd])
            record.y = Spread(y.resolve(element).channel)
            record.height = height.resolve(element)
            record.stacking = stacking
        })
    }

    public init<Data, X>(
        _ data: Data, xStart: PlottableProjection<BarPlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<BarPlot<Content>.DataElement, X>,
        yStart: KeyPath<BarPlot<Content>.DataElement, CGFloat>, yEnd: KeyPath<BarPlot<Content>.DataElement, CGFloat>
    ) where Content == VectorizedBarPlotContent<Data>, Data: RandomAccessCollection, X: Plottable {
        content = VectorizedBarPlotContent(records: madeRecords(data, .bar) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(points: element[keyPath: yStart], element[keyPath: yEnd])
        })
    }

    public init<Data, Y>(
        _ data: Data, xStart: KeyPath<BarPlot<Content>.DataElement, CGFloat>,
        xEnd: KeyPath<BarPlot<Content>.DataElement, CGFloat>,
        yStart: PlottableProjection<BarPlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<BarPlot<Content>.DataElement, Y>
    ) where Content == VectorizedBarPlotContent<Data>, Data: RandomAccessCollection, Y: Plottable {
        content = VectorizedBarPlotContent(records: madeRecords(data, .bar) { element, record in
            record.x = Spread(points: element[keyPath: xStart], element[keyPath: xEnd])
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
        })
    }

}

/// The marks `BarPlot` makes of a collection.
public struct VectorizedBarPlotContent<Data: RandomAccessCollection>: VectorizedChartContent {
    public typealias DataElement = Data.Element
    let records: () -> [MarkRecord]

    nonisolated init(records: @escaping () -> [MarkRecord]) { self.records = records }

    public var body: some ChartContent { MarkList(records: records()) }
}
extension VectorizedBarPlotContent: @unchecked Sendable {}

/// Points drawn from a whole collection.
public struct PointPlot<Content> {
    let content: Content
}

extension PointPlot: ChartContent where Content: ChartContent {
    public var body: some ChartContent { content }
}

extension PointPlot: VectorizedChartContent where Content: VectorizedChartContent {
    public typealias DataElement = Content.DataElement
}

extension PointPlot {
    public init<Data>(
        _ data: Data, x: PlottableProjection<PointPlot<Content>.DataElement, some Plottable>,
        y: PlottableProjection<PointPlot<Content>.DataElement, some Plottable>
    ) where Content == VectorizedPointPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedPointPlotContent(records: madeRecords(data, .point) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
        })
    }

    public init<Data>(
        _ data: Data, x: PlottableProjection<PointPlot<Content>.DataElement, some Plottable>, y: CGFloat? = nil
    ) where Content == VectorizedPointPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedPointPlotContent(records: madeRecords(data, .point) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(points: y, nil)
        })
    }

    public init<Data>(
        _ data: Data, x: PlottableProjection<PointPlot<Content>.DataElement, some Plottable>,
        y: KeyPath<PointPlot<Content>.DataElement, CGFloat>
    ) where Content == VectorizedPointPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedPointPlotContent(records: madeRecords(data, .point) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(points: element[keyPath: y], nil)
        })
    }

    public init<Data>(
        _ data: Data, x: CGFloat? = nil, y: PlottableProjection<PointPlot<Content>.DataElement, some Plottable>
    ) where Content == VectorizedPointPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedPointPlotContent(records: madeRecords(data, .point) { element, record in
            record.x = Spread(points: x, nil)
            record.y = Spread(y.resolve(element).channel)
        })
    }

    public init<Data>(
        _ data: Data, x: KeyPath<Data.Element, CGFloat>,
        y: PlottableProjection<PointPlot<Content>.DataElement, some Plottable>
    ) where Content == VectorizedPointPlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedPointPlotContent(records: madeRecords(data, .point) { element, record in
            record.x = Spread(points: element[keyPath: x], nil)
            record.y = Spread(y.resolve(element).channel)
        })
    }

}

/// The marks `PointPlot` makes of a collection.
public struct VectorizedPointPlotContent<Data: RandomAccessCollection>: VectorizedChartContent {
    public typealias DataElement = Data.Element
    let records: () -> [MarkRecord]

    nonisolated init(records: @escaping () -> [MarkRecord]) { self.records = records }

    public var body: some ChartContent { MarkList(records: records()) }
}
extension VectorizedPointPlotContent: @unchecked Sendable {}
