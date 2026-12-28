// What the engine knows of one mark: where it stands in the data and how it looks.
//
// Used by the marks and plots, which fill it in, and by the layout and drawing, which read it.
// Uses the values of plottable_values.swift and the settings of mark_values.swift.
//
// Main parts, in order: Spread (one axis of a mark), MarkRecord, annotations and effects.

import Foundation
import SwiftUI

enum MarkKind {
    case bar, line, point, area, rule, rectangle, sector
}

/// Where a mark stands along one axis: at a value, between two, or at places given in points.
struct Spread {
    var middle: Channel?
    var start: Channel?
    var end: Channel?
    var startPoints: CGFloat?
    var endPoints: CGFloat?

    init() {}

    init(_ value: Channel) {
        middle = value
        if value.upperLimit != nil {
            start = value
            end = value.upperLimit
            middle = nil
        }
    }

    init(_ start: Channel, _ end: Channel) {
        self.start = start
        self.end = end
    }

    init(points start: CGFloat?, _ end: CGFloat?) {
        startPoints = start
        endPoints = end
    }

    var channels: [Channel] { [middle, start, end].compactMap { $0 } }
    var first: Channel? { middle ?? start ?? end }
}

extension Channel {
    /// Set by a mark that was given a range as one value, so that it covers all of it.
    var upperLimit: Channel? {
        guard let top else { return nil }
        var other = self
        other.value = top
        other.top = nil
        return other
    }
}

struct MarkRecord {
    var kind: MarkKind
    var x = Spread()
    var y = Spread()
    var z = Spread()
    var angle: Channel?
    var series: PlotValue?

    var width = MarkDimension.automatic
    var height = MarkDimension.automatic
    var innerRadius = MarkDimension.automatic
    var outerRadius = MarkDimension.automatic
    var angularInset: CGFloat?
    var roundsInnerVertex = false
    var stacking = MarkStackingMethod.standard

    var style: AnyShapeStyle?
    var styleBy: Channel?
    var symbolShape: AnyChartSymbolShape?
    var symbolView: (() -> AnyView)?
    var symbolBy: Channel?
    var symbolSize: CGSize?
    var symbolSizeBy: Channel?
    var lineStyle: StrokeStyle?
    var lineStyleBy: Channel?
    var positionBy: Channel?
    var positionAxis: Axis?
    var positionSpan = MarkDimension.automatic
    var interpolation: InterpolationMethod?
    var cornerRadius: CGFloat?
    var cornerStyle = RoundedCornerStyle.continuous
    var opacity = 1.0
    var offsets = MarkOffsets()
    var zIndex: Double?
    var alignsWithPlot: Bool?
    var clip: (shape: (CGRect) -> Path, style: FillStyle)?
    var blur: CGFloat = 0
    var shadows: [MarkShadow] = []
    var masks: [MarkRecord] = []
    var annotations: [MarkAnnotation] = []
    var composite: MarkComposite?

    var label: Text?
    var spokenValue: Text?
    var identifier: String?
    var isHidden: Bool?

    /// The element of a vectorized plot this mark was made from, for modifiers that read it.
    var element: Any?
    /// Set for a plot of a function, whose places are only known once the chart has a width.
    var function: FunctionPlot?

    init(_ kind: MarkKind) { self.kind = kind }

}

struct MarkOffsets {
    var xStart: CGFloat = 0
    var xEnd: CGFloat = 0
    var yStart: CGFloat = 0
    var yEnd: CGFloat = 0
}

struct MarkShadow {
    var color: Color
    var radius: CGFloat
    var x: CGFloat
    var y: CGFloat
}

/// A view set beside, above or on a mark.
struct MarkAnnotation {
    var position: AnnotationPosition
    var alignment: Alignment
    var spacing: CGFloat?
    var overflow: AnnotationOverflowResolution
    var content: (AnnotationContext) -> AnyView
}

/// Marks that are drawn together and then changed as one picture.
struct MarkComposite {
    var id: UUID
    var style: ((AnyView) -> AnyView)?
}
