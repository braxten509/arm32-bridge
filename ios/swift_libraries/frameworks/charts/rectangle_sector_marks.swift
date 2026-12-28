// The marks of rectangles and of sectors of a circle.
//
// Used by programs inside a chart's content; read by the layout.
// Uses MarkRecord of mark_record.swift and the values of plottable_values.swift.
//
// Main parts, in order: RectangleMark, SectorMark.

import Foundation
import SwiftUI

/// A rectangle, as of a heat map.
public struct RectangleMark {
    var record: MarkRecord

    public var body: Never { fatalError("a mark has no body") }

    public init<X, Y>(
        x: PlottableValue<X>, y: PlottableValue<Y>, width: MarkDimension = .automatic,
        height: MarkDimension = .automatic
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.rectangle)
        record.x = Spread(x.channel)
        record.y = Spread(y.channel)
        record.width = width
        record.height = height
    }

    public init<X>(
        x: PlottableValue<X>, yStart: CGFloat? = nil, yEnd: CGFloat? = nil, width: MarkDimension = .automatic
    ) where X: Plottable {
        record = MarkRecord(.rectangle)
        record.x = Spread(x.channel)
        record.y = Spread(points: yStart, yEnd)
        record.width = width
    }

    public init<Y>(
        xStart: CGFloat? = nil, xEnd: CGFloat? = nil, y: PlottableValue<Y>, height: MarkDimension = .automatic
    ) where Y: Plottable {
        record = MarkRecord(.rectangle)
        record.x = Spread(points: xStart, xEnd)
        record.y = Spread(y.channel)
        record.height = height
    }

    public init<X, Y>(
        xStart: PlottableValue<X>, xEnd: PlottableValue<X>, y: PlottableValue<Y>, height: MarkDimension = .automatic
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.rectangle)
        record.x = Spread(xStart.channel, xEnd.channel)
        record.y = Spread(y.channel)
        record.height = height
    }

    public init<X>(
        xStart: PlottableValue<X>, xEnd: PlottableValue<X>, yStart: CGFloat? = nil, yEnd: CGFloat? = nil
    ) where X: Plottable {
        record = MarkRecord(.rectangle)
        record.x = Spread(xStart.channel, xEnd.channel)
        record.y = Spread(points: yStart, yEnd)
    }

    public init<X, Y>(
        x: PlottableValue<X>, yStart: PlottableValue<Y>, yEnd: PlottableValue<Y>, width: MarkDimension = .automatic
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.rectangle)
        record.x = Spread(x.channel)
        record.y = Spread(yStart.channel, yEnd.channel)
        record.width = width
    }

    public init<Y>(
        xStart: CGFloat? = nil, xEnd: CGFloat? = nil, yStart: PlottableValue<Y>, yEnd: PlottableValue<Y>
    ) where Y: Plottable {
        record = MarkRecord(.rectangle)
        record.x = Spread(points: xStart, xEnd)
        record.y = Spread(yStart.channel, yEnd.channel)
    }

    public init<X, Y>(
        xStart: PlottableValue<X>, xEnd: PlottableValue<X>, yStart: PlottableValue<Y>, yEnd: PlottableValue<Y>
    ) where X: Plottable, Y: Plottable {
        record = MarkRecord(.rectangle)
        record.x = Spread(xStart.channel, xEnd.channel)
        record.y = Spread(yStart.channel, yEnd.channel)
    }

    public init(xStart: CGFloat? = nil, xEnd: CGFloat? = nil, yStart: CGFloat? = nil, yEnd: CGFloat? = nil) {
        record = MarkRecord(.rectangle)
        record.x = Spread(points: xStart, xEnd)
        record.y = Spread(points: yStart, yEnd)
    }

}

extension RectangleMark: ChartContent {
    public typealias Body = Never
    public static func _collectChartContent(
        content: RectangleMark, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: [content.record])
    }
}
extension RectangleMark: @unchecked Sendable {}

/// A sector of a pie or a ring.
public struct SectorMark {
    var record: MarkRecord

    public init(
        angle: PlottableValue<some Plottable>, innerRadius: MarkDimension = .automatic,
        outerRadius: MarkDimension = .automatic, angularInset: CGFloat? = nil
    ) {
        record = MarkRecord(.sector)
        record.angle = angle.channel
        record.innerRadius = innerRadius
        record.outerRadius = outerRadius
        record.angularInset = angularInset
    }

    /// A sector whose inner tip is rounded too, when its corners are.
    public init(
        angle: PlottableValue<some Plottable>, innerRadius: MarkDimension = .automatic,
        outerRadius: MarkDimension = .automatic, roundInnerVertex: Bool, angularInset: CGFloat? = nil
    ) {
        self.init(angle: angle, innerRadius: innerRadius, outerRadius: outerRadius, angularInset: angularInset)
        record.roundsInnerVertex = roundInnerVertex
    }
}

extension SectorMark: ChartContent {
    public typealias Body = Never
    public static func _collectChartContent(
        content: SectorMark, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: [content.record])
    }
}
extension SectorMark: @unchecked Sendable {}
