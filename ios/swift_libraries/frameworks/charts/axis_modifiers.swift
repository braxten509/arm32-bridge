// The modifiers of axes, axis titles, the legend and the plot's and axes' styles.
//
// Used by programs on a chart.
// Uses the settings of chart_settings.swift.
//
// Main parts, in order: axis visibility and content, axis titles, legend, plot and axis styles.

import Foundation
import SwiftUI

extension View {
    nonisolated public func chartXAxis(_ visibility: Visibility) -> some View {
        changingChart { $0.xAxis.hidden = visibility == .automatic ? nil : visibility == .hidden }
    }

    nonisolated public func chartYAxis(_ visibility: Visibility) -> some View {
        changingChart { $0.yAxis.hidden = visibility == .automatic ? nil : visibility == .hidden }
    }

    nonisolated public func chartZAxis(_ visibility: Visibility) -> some View {
        changingChart { $0.zAxis.hidden = visibility == .automatic ? nil : visibility == .hidden }
    }

    nonisolated public func chartXAxis<Content: AxisContent>(
        @AxisContentBuilder content: () -> Content
    ) -> some View {
        let specs = axisSpecs(of: content())
        return changingChart { $0.xAxis.specs = specs }
    }

    nonisolated public func chartYAxis<Content: AxisContent>(
        @AxisContentBuilder content: () -> Content
    ) -> some View {
        let specs = axisSpecs(of: content())
        return changingChart { $0.yAxis.specs = specs }
    }

    nonisolated public func chartZAxis<Content: AxisContent>(
        @AxisContentBuilder content: () -> Content
    ) -> some View {
        let specs = axisSpecs(of: content())
        return changingChart { $0.zAxis.specs = specs }
    }
}

private extension View {
    nonisolated func axisTitle(
        _ axis: WritableKeyPath<ChartSettings, AxisSetting>, _ position: AnnotationPosition,
        _ alignment: Alignment?, _ spacing: CGFloat?, _ content: AnyView
    ) -> some View {
        let title = AxisTitle(position: position, alignment: alignment, spacing: spacing, content: content)
        return changingChart { $0[keyPath: axis].title = title }
    }
}

extension View {
    public func chartXAxisLabel<C: View>(
        position: AnnotationPosition = .automatic, alignment: Alignment? = nil, spacing: CGFloat? = nil,
        @ViewBuilder content: () -> C
    ) -> some View {
        axisTitle(\.xAxis, position, alignment, spacing, AnyView(content()))
    }

    public func chartXAxisLabel(
        _ labelKey: LocalizedStringKey, position: AnnotationPosition = .automatic, alignment: Alignment? = nil,
        spacing: CGFloat? = nil
    ) -> some View {
        axisTitle(\.xAxis, position, alignment, spacing, AnyView(Text(labelKey)))
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public func chartXAxisLabel(
        _ labelResource: LocalizedStringResource, position: AnnotationPosition = .automatic,
        alignment: Alignment? = nil, spacing: CGFloat? = nil
    ) -> some View {
        chartXAxisLabel(position: position, alignment: alignment, spacing: spacing) {
            Text(labelResource)
        }
    }

    @_disfavoredOverload
    public func chartXAxisLabel<S: StringProtocol>(
        _ label: S, position: AnnotationPosition = .automatic, alignment: Alignment? = nil,
        spacing: CGFloat? = nil
    ) -> some View {
        axisTitle(\.xAxis, position, alignment, spacing, AnyView(Text(label)))
    }

    public func chartYAxisLabel<C: View>(
        position: AnnotationPosition = .automatic, alignment: Alignment? = nil, spacing: CGFloat? = nil,
        @ViewBuilder content: () -> C
    ) -> some View {
        axisTitle(\.yAxis, position, alignment, spacing, AnyView(content()))
    }

    public func chartYAxisLabel(
        _ labelKey: LocalizedStringKey, position: AnnotationPosition = .automatic, alignment: Alignment? = nil,
        spacing: CGFloat? = nil
    ) -> some View {
        axisTitle(\.yAxis, position, alignment, spacing, AnyView(Text(labelKey)))
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public func chartYAxisLabel(
        _ labelResource: LocalizedStringResource, position: AnnotationPosition = .automatic,
        alignment: Alignment? = nil, spacing: CGFloat? = nil
    ) -> some View {
        chartYAxisLabel(position: position, alignment: alignment, spacing: spacing) {
            Text(labelResource)
        }
    }

    @_disfavoredOverload
    public func chartYAxisLabel<S: StringProtocol>(
        _ label: S, position: AnnotationPosition = .automatic, alignment: Alignment? = nil,
        spacing: CGFloat? = nil
    ) -> some View {
        axisTitle(\.yAxis, position, alignment, spacing, AnyView(Text(label)))
    }

    public func chartZAxisLabel(
        _ labelKey: LocalizedStringKey, position: AnnotationPosition = .automatic, alignment: Alignment? = nil,
        spacing: CGFloat? = nil
    ) -> some View {
        axisTitle(\.zAxis, position, alignment, spacing, AnyView(Text(labelKey)))
    }

    @_disfavoredOverload
    public func chartZAxisLabel(
        _ labelResource: LocalizedStringResource, position: AnnotationPosition = .automatic,
        alignment: Alignment? = nil, spacing: CGFloat? = nil
    ) -> some View {
        axisTitle(\.zAxis, position, alignment, spacing, AnyView(Text(labelResource)))
    }

    @_disfavoredOverload
    public func chartZAxisLabel(
        _ label: some StringProtocol, position: AnnotationPosition = .automatic, alignment: Alignment? = nil,
        spacing: CGFloat? = nil
    ) -> some View {
        axisTitle(\.zAxis, position, alignment, spacing, AnyView(Text(label)))
    }
}

extension View {
    public func chartLegend<Content: View>(
        position: AnnotationPosition = .automatic, alignment: Alignment? = nil, spacing: CGFloat? = nil,
        @ViewBuilder content: () -> Content
    ) -> some View {
        let shown = AnyView(content())
        return changingChart {
            $0.legend = LegendSetting(hidden: false, position: position, alignment: alignment, spacing: spacing,
                                      content: shown)
        }
    }

    nonisolated public func chartLegend(
        position: AnnotationPosition = .automatic, alignment: Alignment? = nil, spacing: CGFloat? = nil
    ) -> some View {
        changingChart {
            $0.legend.position = position
            $0.legend.alignment = alignment
            $0.legend.spacing = spacing
        }
    }

    nonisolated public func chartLegend(_ visibility: Visibility) -> some View {
        changingChart { $0.legend.hidden = visibility == .automatic ? nil : visibility == .hidden }
    }
}

extension View {
    nonisolated public func chartPlotStyle<Content: View>(
        @ViewBuilder content: @escaping (ChartPlotContent) -> Content
    ) -> some View {
        changingChart { $0.plotStyles.insert({ AnyView(content($0)) }, at: 0) }
    }

    nonisolated public func chartXAxisStyle<Content: View>(
        @ViewBuilder content: @escaping (ChartAxisContent) -> Content
    ) -> some View {
        changingChart { $0.xAxis.style = { AnyView(content($0)) } }
    }

    nonisolated public func chartYAxisStyle<Content: View>(
        @ViewBuilder content: @escaping (ChartAxisContent) -> Content
    ) -> some View {
        changingChart { $0.yAxis.style = { AnyView(content($0)) } }
    }
}

/// The plot itself, as a program's plot style is given it.
public struct ChartPlotContent: View {
    let plot: AnyView

    public var body: some View { plot }
}
extension ChartPlotContent: @unchecked Sendable {}

/// The labels of an axis, as a program's axis style is given them.
public struct ChartAxisContent: View {
    let axis: AnyView

    public var body: some View { axis }
}
extension ChartAxisContent: @unchecked Sendable {}
