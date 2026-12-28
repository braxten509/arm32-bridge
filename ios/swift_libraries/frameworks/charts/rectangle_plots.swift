// The vectorized plots of rectangles.
//
// Used by programs inside a chart's content, with whole collections at once.
// Uses MarkRecord of mark_record.swift and the projections of plottable_values.swift.
//
// Main parts, in order: RectanglePlot.

import Foundation
import SwiftUI

/// Rectangles drawn from a whole collection.
public struct RectanglePlot<Content> {
    let content: Content
}

extension RectanglePlot: ChartContent where Content: ChartContent {
    public var body: some ChartContent { content }
}

extension RectanglePlot: VectorizedChartContent where Content: VectorizedChartContent {
    public typealias DataElement = Content.DataElement
}

extension RectanglePlot {
    public init<Data>(
        _ data: Data, x: PlottableProjection<RectanglePlot<Content>.DataElement, some Plottable>,
        y: PlottableProjection<RectanglePlot<Content>.DataElement, some Plottable>,
        width: MarkDimensions<RectanglePlot<Content>.DataElement> = .automatic,
        height: MarkDimensions<RectanglePlot<Content>.DataElement> = .automatic
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
            record.width = width.resolve(element)
            record.height = height.resolve(element)
        })
    }

    public init<Data, X>(
        _ data: Data, xStart: PlottableProjection<RectanglePlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<RectanglePlot<Content>.DataElement, X>,
        y: PlottableProjection<RectanglePlot<Content>.DataElement, some Plottable>,
        height: MarkDimensions<RectanglePlot<Content>.DataElement> = .automatic
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection, X: Plottable {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(y.resolve(element).channel)
            record.height = height.resolve(element)
        })
    }

    public init<Data, Y>(
        _ data: Data, x: PlottableProjection<RectanglePlot<Content>.DataElement, some Plottable>,
        yStart: PlottableProjection<RectanglePlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<RectanglePlot<Content>.DataElement, Y>,
        width: MarkDimensions<RectanglePlot<Content>.DataElement> = .automatic
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection, Y: Plottable {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
            record.width = width.resolve(element)
        })
    }

    public init<Data, X, Y>(
        _ data: Data, xStart: PlottableProjection<RectanglePlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<RectanglePlot<Content>.DataElement, X>,
        yStart: PlottableProjection<RectanglePlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<RectanglePlot<Content>.DataElement, Y>
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection, X: Plottable, Y: Plottable {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
        })
    }

}

extension RectanglePlot {
    public init<Data>(
        _ data: Data, x: PlottableProjection<RectanglePlot<Content>.DataElement, some Plottable>,
        yStart: CGFloat? = nil, yEnd: CGFloat? = nil,
        width: MarkDimensions<RectanglePlot<Content>.DataElement> = .automatic
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(points: yStart, yEnd)
            record.width = width.resolve(element)
        })
    }

    public init<Data>(
        _ data: Data, xStart: CGFloat? = nil, xEnd: CGFloat? = nil,
        y: PlottableProjection<RectanglePlot<Content>.DataElement, some Plottable>,
        height: MarkDimensions<RectanglePlot<Content>.DataElement> = .automatic
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(points: xStart, xEnd)
            record.y = Spread(y.resolve(element).channel)
            record.height = height.resolve(element)
        })
    }

    public init<Data, X>(
        _ data: Data, xStart: PlottableProjection<RectanglePlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<RectanglePlot<Content>.DataElement, X>, yStart: CGFloat? = nil,
        yEnd: CGFloat? = nil
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection, X: Plottable {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(points: yStart, yEnd)
        })
    }

    public init<Data, Y>(
        _ data: Data, xStart: CGFloat? = nil, xEnd: CGFloat? = nil,
        yStart: PlottableProjection<RectanglePlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<RectanglePlot<Content>.DataElement, Y>
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection, Y: Plottable {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(points: xStart, xEnd)
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
        })
    }

}

extension RectanglePlot {
    public init<Data>(
        _ data: Data, x: PlottableProjection<RectanglePlot<Content>.DataElement, some Plottable>,
        yStart: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>,
        yEnd: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>,
        width: MarkDimensions<RectanglePlot<Content>.DataElement> = .automatic
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(x.resolve(element).channel)
            record.y = Spread(points: element[keyPath: yStart], element[keyPath: yEnd])
            record.width = width.resolve(element)
        })
    }

    public init<Data>(
        _ data: Data, xStart: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>,
        xEnd: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>,
        y: PlottableProjection<RectanglePlot<Content>.DataElement, some Plottable>,
        height: MarkDimensions<RectanglePlot<Content>.DataElement> = .automatic
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(points: element[keyPath: xStart], element[keyPath: xEnd])
            record.y = Spread(y.resolve(element).channel)
            record.height = height.resolve(element)
        })
    }

    public init<Data, X>(
        _ data: Data, xStart: PlottableProjection<RectanglePlot<Content>.DataElement, X>,
        xEnd: PlottableProjection<RectanglePlot<Content>.DataElement, X>,
        yStart: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>,
        yEnd: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection, X: Plottable {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(xStart.resolve(element).channel, xEnd.resolve(element).channel)
            record.y = Spread(points: element[keyPath: yStart], element[keyPath: yEnd])
        })
    }

    public init<Data, Y>(
        _ data: Data, xStart: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>,
        xEnd: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>,
        yStart: PlottableProjection<RectanglePlot<Content>.DataElement, Y>,
        yEnd: PlottableProjection<RectanglePlot<Content>.DataElement, Y>
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection, Y: Plottable {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(points: element[keyPath: xStart], element[keyPath: xEnd])
            record.y = Spread(yStart.resolve(element).channel, yEnd.resolve(element).channel)
        })
    }

    public init<Data>(
        _ data: Data, xStart: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>,
        xEnd: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>,
        yStart: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>,
        yEnd: KeyPath<RectanglePlot<Content>.DataElement, CGFloat>
    ) where Content == VectorizedRectanglePlotContent<Data>, Data: RandomAccessCollection {
        content = VectorizedRectanglePlotContent(records: madeRecords(data, .rectangle) { element, record in
            record.x = Spread(points: element[keyPath: xStart], element[keyPath: xEnd])
            record.y = Spread(points: element[keyPath: yStart], element[keyPath: yEnd])
        })
    }

}

/// The marks `RectanglePlot` makes of a collection.
public struct VectorizedRectanglePlotContent<Data: RandomAccessCollection>: VectorizedChartContent {
    public typealias DataElement = Data.Element
    let records: () -> [MarkRecord]

    nonisolated init(records: @escaping () -> [MarkRecord]) { self.records = records }

    public var body: some ChartContent { MarkList(records: records()) }
}
extension VectorizedRectanglePlotContent: @unchecked Sendable {}
