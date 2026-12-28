// The marks of areas and rules.
//
// Used by programs inside a chart's content; read by the layout.
// Uses MarkRecord of mark_record.swift and the values of plottable_values.swift.
//
// Main parts, in order: AreaMark, RuleMark.

import Foundation
import SwiftUI

/// One place of a filled area; the places of a series are joined.
public struct AreaMark {
    var record: MarkRecord

    public init<X, Y>(
        x: PlottableValue<X>, y: PlottableValue<Y>, stacking: MarkStackingMethod = .standard
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.area)
        record.x = Spread(x.channel)
        record.y = Spread(y.channel)
        record.stacking = stacking
    }

    public init<X, Y>(
        xStart: PlottableValue<X>, xEnd: PlottableValue<X>, y: PlottableValue<Y>
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.area)
        record.x = Spread(xStart.channel, xEnd.channel)
        record.y = Spread(y.channel)
        record.stacking = .unstacked
    }

    public init<X, Y>(
        x: PlottableValue<X>, yStart: PlottableValue<Y>, yEnd: PlottableValue<Y>
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.area)
        record.x = Spread(x.channel)
        record.y = Spread(yStart.channel, yEnd.channel)
        record.stacking = .unstacked
    }

    public init<X, Y, S>(
        x: PlottableValue<X>, y: PlottableValue<Y>, series: PlottableValue<S>,
        stacking: MarkStackingMethod = .standard
    ) where X: Plottable, Y: Plottable, S: Plottable {
        record = MarkRecord(.area)
        record.x = Spread(x.channel)
        record.y = Spread(y.channel)
        record.stacking = stacking
        record.series = series.channel.value
    }

    public init<X, Y, S>(
        xStart: PlottableValue<X>, xEnd: PlottableValue<X>, y: PlottableValue<Y>, series: PlottableValue<S>
    ) where X: Plottable, Y: Plottable, S: Plottable {
        record = MarkRecord(.area)
        record.x = Spread(xStart.channel, xEnd.channel)
        record.y = Spread(y.channel)
        record.stacking = .unstacked
        record.series = series.channel.value
    }

    public init<X, Y, S>(
        x: PlottableValue<X>, yStart: PlottableValue<Y>, yEnd: PlottableValue<Y>, series: PlottableValue<S>
    ) where X: Plottable, Y: Plottable, S: Plottable {
        record = MarkRecord(.area)
        record.x = Spread(x.channel)
        record.y = Spread(yStart.channel, yEnd.channel)
        record.stacking = .unstacked
        record.series = series.channel.value
    }

}

extension AreaMark: ChartContent {
    public typealias Body = Never
    public static func _collectChartContent(
        content: AreaMark, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: [content.record])
    }
}
extension AreaMark: @unchecked Sendable {}

/// A straight line, across the plot or between two values.
public struct RuleMark {
    var record: MarkRecord

    public var body: Never { fatalError("a mark has no body") }

    public init<Y>(xStart: CGFloat? = nil, xEnd: CGFloat? = nil, y: PlottableValue<Y>) where Y: Plottable {
        record = MarkRecord(.rule)
        record.x = Spread(points: xStart, xEnd)
        record.y = Spread(y.channel)
    }

    public init<X, Y>(
        xStart: PlottableValue<X>, xEnd: PlottableValue<X>, y: PlottableValue<Y>
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.rule)
        record.x = Spread(xStart.channel, xEnd.channel)
        record.y = Spread(y.channel)
    }

    public init<X>(xStart: PlottableValue<X>, xEnd: PlottableValue<X>, y: CGFloat? = nil) where X: Plottable {
        record = MarkRecord(.rule)
        record.x = Spread(xStart.channel, xEnd.channel)
        record.y = Spread(points: y, nil)
    }

    public init<X>(x: PlottableValue<X>, yStart: CGFloat? = nil, yEnd: CGFloat? = nil) where X: Plottable {
        record = MarkRecord(.rule)
        record.x = Spread(x.channel)
        record.y = Spread(points: yStart, yEnd)
    }

    public init<X, Y>(
        x: PlottableValue<X>, yStart: PlottableValue<Y>, yEnd: PlottableValue<Y>
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.rule)
        record.x = Spread(x.channel)
        record.y = Spread(yStart.channel, yEnd.channel)
    }

    public init<Y>(x: CGFloat? = nil, yStart: PlottableValue<Y>, yEnd: PlottableValue<Y>) where Y: Plottable {
        record = MarkRecord(.rule)
        record.x = Spread(points: x, nil)
        record.y = Spread(yStart.channel, yEnd.channel)
    }

}

extension RuleMark: ChartContent {
    public typealias Body = Never
    public static func _collectChartContent(
        content: RuleMark, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: [content.record])
    }
}
extension RuleMark: @unchecked Sendable {}
