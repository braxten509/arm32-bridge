// The marks of bars, lines and points.
//
// Used by programs inside a chart's content; read by the layout.
// Uses MarkRecord of mark_record.swift and the values of plottable_values.swift.
//
// Main parts, in order: BarMark, LineMark, PointMark.

import Foundation
import SwiftUI

/// A bar.
public struct BarMark {
    var record: MarkRecord

    public init<X, Y>(
        x: PlottableValue<X>, y: PlottableValue<Y>, width: MarkDimension = .automatic,
        height: MarkDimension = .automatic, stacking: MarkStackingMethod = .standard
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.bar)
        record.x = Spread(x.channel)
        record.y = Spread(y.channel)
        record.width = width
        record.height = height
        record.stacking = stacking
    }

    public init<X>(
        x: PlottableValue<X>, yStart: CGFloat? = nil, yEnd: CGFloat? = nil, width: MarkDimension = .automatic,
        stacking: MarkStackingMethod = .standard
    ) where X: Plottable {
        record = MarkRecord(.bar)
        record.x = Spread(x.channel)
        record.y = Spread(points: yStart, yEnd)
        record.width = width
        record.stacking = stacking
    }

    public init<Y>(
        xStart: CGFloat? = nil, xEnd: CGFloat? = nil, y: PlottableValue<Y>, height: MarkDimension = .automatic,
        stacking: MarkStackingMethod = .standard
    ) where Y: Plottable {
        record = MarkRecord(.bar)
        record.x = Spread(points: xStart, xEnd)
        record.y = Spread(y.channel)
        record.height = height
        record.stacking = stacking
    }

    public init<X, Y>(
        xStart: PlottableValue<X>, xEnd: PlottableValue<X>, y: PlottableValue<Y>, height: MarkDimension = .automatic
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.bar)
        record.x = Spread(xStart.channel, xEnd.channel)
        record.y = Spread(y.channel)
        record.height = height
    }

    public init<X>(
        xStart: PlottableValue<X>, xEnd: PlottableValue<X>, yStart: CGFloat? = nil, yEnd: CGFloat? = nil
    ) where X: Plottable {
        record = MarkRecord(.bar)
        record.x = Spread(xStart.channel, xEnd.channel)
        record.y = Spread(points: yStart, yEnd)
    }

    public init<X, Y>(
        x: PlottableValue<X>, yStart: PlottableValue<Y>, yEnd: PlottableValue<Y>, width: MarkDimension = .automatic
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.bar)
        record.x = Spread(x.channel)
        record.y = Spread(yStart.channel, yEnd.channel)
        record.width = width
    }

    public init<Y>(
        xStart: CGFloat? = nil, xEnd: CGFloat? = nil, yStart: PlottableValue<Y>, yEnd: PlottableValue<Y>
    ) where Y: Plottable {
        record = MarkRecord(.bar)
        record.x = Spread(points: xStart, xEnd)
        record.y = Spread(yStart.channel, yEnd.channel)
    }

}

extension BarMark: ChartContent {
    public typealias Body = Never
    public static func _collectChartContent(
        content: BarMark, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: [content.record])
    }
}
extension BarMark: @unchecked Sendable {}

/// One point of a line; the points of a series are joined.
public struct LineMark {
    var record: MarkRecord

    public init<X, Y>(x: PlottableValue<X>, y: PlottableValue<Y>) where X: Plottable, Y: Plottable {
        record = MarkRecord(.line)
        record.x = Spread(x.channel)
        record.y = Spread(y.channel)
    }

    public init<X, Y, S>(
        x: PlottableValue<X>, y: PlottableValue<Y>, series: PlottableValue<S>
    ) where X: Plottable, Y: Plottable, S: Plottable {
        record = MarkRecord(.line)
        record.x = Spread(x.channel)
        record.y = Spread(y.channel)
        record.series = series.channel.value
    }

}

extension LineMark: ChartContent {
    public typealias Body = Never
    public static func _collectChartContent(
        content: LineMark, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: [content.record])
    }
}
extension LineMark: @unchecked Sendable {}

/// A point, drawn with a symbol.
public struct PointMark {
    var record: MarkRecord

    public var body: Never { fatalError("a mark has no body") }

    public init<X, Y>(x: PlottableValue<X>, y: PlottableValue<Y>) where X: Plottable, Y: Plottable {
        record = MarkRecord(.point)
        record.x = Spread(x.channel)
        record.y = Spread(y.channel)
    }

    public init<X>(x: PlottableValue<X>, y: CGFloat? = nil) where X: Plottable {
        record = MarkRecord(.point)
        record.x = Spread(x.channel)
        record.y = Spread(points: y, nil)
    }

    public init<Y>(x: CGFloat? = nil, y: PlottableValue<Y>) where Y: Plottable {
        record = MarkRecord(.point)
        record.x = Spread(points: x, nil)
        record.y = Spread(y.channel)
    }

}

extension PointMark: ChartContent {
    public typealias Body = Never
    public static func _collectChartContent(
        content: PointMark, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: [content.record])
    }
}
extension PointMark: @unchecked Sendable {}
