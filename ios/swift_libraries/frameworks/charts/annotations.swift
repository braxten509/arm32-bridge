// Views a program sets beside or on marks, and where they go.
//
// Used by programs on marks; read by the drawing.
// Uses MarkAnnotation of mark_record.swift.
//
// Main parts, in order: AnnotationPosition, AnnotationContext, AnnotationOverflowResolution, the modifiers.

import Foundation
import SwiftUI

/// The side of a mark an annotation, a legend or an axis title is set on.
public struct AnnotationPosition: Equatable {
    enum Place {
        case automatic, overlay, top, bottom, leading, trailing, topLeading, topTrailing, bottomLeading
        case bottomTrailing
    }
    var place: Place

    public static let automatic = AnnotationPosition(place: .automatic)
    public static let overlay = AnnotationPosition(place: .overlay)
    public static let top = AnnotationPosition(place: .top)
    public static let bottom = AnnotationPosition(place: .bottom)
    public static let leading = AnnotationPosition(place: .leading)
    public static let trailing = AnnotationPosition(place: .trailing)
    public static let topLeading = AnnotationPosition(place: .topLeading)
    public static let topTrailing = AnnotationPosition(place: .topTrailing)
    public static let bottomLeading = AnnotationPosition(place: .bottomLeading)
    public static let bottomTrailing = AnnotationPosition(place: .bottomTrailing)
}

/// What an annotation can know of the mark it belongs to.
public struct AnnotationContext {
    public let targetSize: CGSize
}

/// What is done with an annotation that would stick out of the chart.
public struct AnnotationOverflowResolution {
    public struct Strategy {
        enum Form { case fit, padScale, disabled, automatic }
        var form: Form
        var boundary = Boundary.automatic

        public static let fit = Strategy(form: .fit)
        public static func fit(to boundary: Boundary) -> Strategy { Strategy(form: .fit, boundary: boundary) }
        public static let padScale = Strategy(form: .padScale)
        public static let disabled = Strategy(form: .disabled)
        public static let automatic = Strategy(form: .automatic)
    }

    public struct Boundary {
        enum Edge { case plot, chart, automatic }
        var edge: Edge

        public static let plot = Boundary(edge: .plot)
        public static let chart = Boundary(edge: .chart)
        public static let automatic = Boundary(edge: .automatic)
    }

    var x: Strategy
    var y: Strategy

    public init(x: Strategy = .automatic, y: Strategy = .automatic) {
        self.x = x
        self.y = y
    }

    public static let automatic = AnnotationOverflowResolution()
}

extension ChartContent {
    public func annotation<C: View>(
        position: AnnotationPosition = .automatic, alignment: Alignment = .center, spacing: CGFloat? = nil,
        @ViewBuilder content: () -> C
    ) -> some ChartContent {
        let shown = content()
        return annotated(position, alignment, spacing, .automatic) { _ in AnyView(shown) }
    }

    public func annotation<C: View>(
        position: AnnotationPosition = .automatic, alignment: Alignment = .center, spacing: CGFloat? = nil,
        @ViewBuilder content: @escaping (AnnotationContext) -> C
    ) -> some ChartContent {
        return annotated(position, alignment, spacing, .automatic) { AnyView(content($0)) }
    }

    public func annotation<C: View>(
        position: AnnotationPosition = .automatic, alignment: Alignment = .center, spacing: CGFloat? = nil,
        overflowResolution: AnnotationOverflowResolution, @ViewBuilder content: () -> C
    ) -> some ChartContent {
        let shown = content()
        return annotated(position, alignment, spacing, overflowResolution) { _ in AnyView(shown) }
    }

    public func annotation<C: View>(
        position: AnnotationPosition = .automatic, alignment: Alignment = .center, spacing: CGFloat? = nil,
        overflowResolution: AnnotationOverflowResolution,
        @ViewBuilder content: @escaping (AnnotationContext) -> C
    ) -> some ChartContent {
        return annotated(position, alignment, spacing, overflowResolution) { AnyView(content($0)) }
    }

    private func annotated(
        _ position: AnnotationPosition, _ alignment: Alignment, _ spacing: CGFloat?,
        _ overflow: AnnotationOverflowResolution, _ content: @escaping (AnnotationContext) -> AnyView
    ) -> ChangedContent<Self> {
        let note = MarkAnnotation(position: position, alignment: alignment, spacing: spacing, overflow: overflow,
                                  content: content)
        return changingMarks { $0.annotations.append(note) }
    }
}
