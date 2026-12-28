// Everything the chart's view modifiers set, handed down to the chart through the environment.
//
// Used by the modifiers, which write it, and by the chart view, which reads it.
// Uses the scales of scales.swift and the axis specs of axis_marks.swift.
//
// Main parts, in order: the settings of one scale, axis, legend and scroll, ChartSettings, its environment key.

import Foundation
import SwiftUI

/// What was set of a scale that places marks.
struct PlaceScaleSetting {
    var domain: _ScaleDomainOutputs?
    var range: _ScaleRangeOutputs<CGFloat>?
    var type: ScaleType?
}

/// What was set of a scale that gives marks their looks.
struct LookScaleSetting<Look> {
    var domain: _ScaleDomainOutputs?
    var range: _ScaleRangeOutputs<Look>?
    var type: ScaleType?
    var mapping: ((PlotValue) -> Look?)?
}

struct AxisSetting {
    var hidden: Bool?
    var specs: [AxisMarksSpec]?
    var title: AxisTitle?
    var style: ((ChartAxisContent) -> AnyView)?
}

struct AxisTitle {
    var position: AnnotationPosition
    var alignment: Alignment?
    var spacing: CGFloat?
    var content: AnyView
}

struct LegendSetting {
    var hidden: Bool?
    var position: AnnotationPosition = .automatic
    var alignment: Alignment?
    var spacing: CGFloat?
    var content: AnyView?
}

/// Where the program keeps the value a scrolled chart starts at.
struct ScrollLink {
    var initial: PlotValue?
    var read: (() -> PlotValue?)?
    var write: ((PlotValue) -> Void)?
}

struct ScrollSetting {
    var axes: Axis.Set = []
    var visibleX: Double?
    var visibleY: Double?
    var x = ScrollLink()
    var y = ScrollLink()
    var behavior: (any ChartScrollTargetBehavior)?
}

struct ChartSettings {
    var x = PlaceScaleSetting()
    var y = PlaceScaleSetting()
    var z = PlaceScaleSetting()
    var xAxis = AxisSetting()
    var yAxis = AxisSetting()
    var zAxis = AxisSetting()
    var legend = LegendSetting()
    var style = LookScaleSetting<AnyShapeStyle>()
    var symbol = LookScaleSetting<AnyChartSymbolShape>()
    var lineStyle = LookScaleSetting<StrokeStyle>()
    var symbolSize = LookScaleSetting<CGFloat>()
    var backgrounds: [ProxyLayer] = []
    var overlays: [ProxyLayer] = []
    var plotStyles: [(ChartPlotContent) -> AnyView] = []
    var selection = SelectionSetting()
    var scroll = ScrollSetting()
    var pose = Chart3DPose.default
    var poseBinding: Binding<Chart3DPose>?
    var projection = Chart3DCameraProjection.automatic
    var rendering = Chart3DRenderingStyle.automatic
}

/// A view of the program's that lies over or under the chart and may ask it about places.
struct ProxyLayer {
    var alignment: Alignment
    var content: (ChartProxy) -> AnyView
}

private struct ChartSettingsKey: EnvironmentKey {
    static var defaultValue: ChartSettings { ChartSettings() }
}

extension EnvironmentValues {
    var chartSettings: ChartSettings {
        get { self[ChartSettingsKey.self] }
        set { self[ChartSettingsKey.self] = newValue }
    }
}

extension View {
    nonisolated func changingChart(_ change: @escaping (inout ChartSettings) -> Void) -> some View {
        return transformEnvironment(\.chartSettings, transform: change)
    }
}
