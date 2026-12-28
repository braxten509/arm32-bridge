// Picking values by touching the chart, and a program's own gesture on it.
//
// Used by programs through chartXSelection and the like, and by the chart view, which lays the touch layer.
// Uses the chart proxy of chart_proxy.swift.
//
// Main parts, in order: what was asked for, the modifiers, the touch layer.

import Foundation
import SwiftUI

/// Where the chosen values go.
struct SelectionSetting {
    var x: ((PlotValue?) -> Void)?
    var xRange: ((PlotValue?, PlotValue?) -> Void)?
    var y: ((PlotValue?) -> Void)?
    var yRange: ((PlotValue?, PlotValue?) -> Void)?
    var z: ((PlotValue?) -> Void)?
    var zRange: ((PlotValue?, PlotValue?) -> Void)?
    var angle: ((PlotValue?) -> Void)?
    /// The program's own gesture, which takes the place of the chart's.
    var gesture: ((ChartProxy, AnyView) -> AnyView)?

    var isAsked: Bool { x != nil || xRange != nil || y != nil || yRange != nil || angle != nil }
}

private func written<P: Plottable>(_ value: Binding<P?>) -> (PlotValue?) -> Void {
    return { value.wrappedValue = $0.flatMap { typedValue($0, as: P.self) } }
}

private func written<P: Plottable & Comparable>(
    _ range: Binding<ClosedRange<P>?>
) -> (PlotValue?, PlotValue?) -> Void {
    return { first, second in
        guard let one = first.flatMap({ typedValue($0, as: P.self) }),
              let two = second.flatMap({ typedValue($0, as: P.self) })
        else {
            range.wrappedValue = nil
            return
        }
        range.wrappedValue = min(one, two)...max(one, two)
    }
}

extension View {
    nonisolated public func chartXSelection<P: Plottable>(value: Binding<P?>) -> some View {
        changingChart { $0.selection.x = written(value) }
    }

    nonisolated public func chartXSelection<P: Plottable & Comparable>(
        range: Binding<ClosedRange<P>?>
    ) -> some View {
        changingChart { $0.selection.xRange = written(range) }
    }

    nonisolated public func chartYSelection<P: Plottable>(value: Binding<P?>) -> some View {
        changingChart { $0.selection.y = written(value) }
    }

    nonisolated public func chartYSelection<P: Plottable & Comparable>(
        range: Binding<ClosedRange<P>?>
    ) -> some View {
        changingChart { $0.selection.yRange = written(range) }
    }

    nonisolated public func chartAngleSelection<P: Plottable>(value: Binding<P?>) -> some View {
        changingChart { $0.selection.angle = written(value) }
    }

    /// The form without a label that programs built for earlier releases ask for.
    nonisolated public func chartAngleSelection<P: Plottable>(_ selection: Binding<P?>) -> some View {
        chartAngleSelection(value: selection)
    }

    nonisolated public func chartZSelection<P: Plottable>(value: Binding<P?>) -> some View {
        changingChart { $0.selection.z = written(value) }
    }

    nonisolated public func chartZSelection<P: Plottable & Comparable>(
        range: Binding<ClosedRange<P>?>
    ) -> some View {
        changingChart { $0.selection.zRange = written(range) }
    }

    nonisolated public func chartGesture(
        _ gesture: @escaping (ChartProxy) -> some Gesture
    ) -> some View {
        changingChart { $0.selection.gesture = { proxy, view in AnyView(view.gesture(gesture(proxy))) } }
    }
}

/// Lies over the plot and takes the touches that choose values.
struct SelectionLayer: View {
    let proxy: ChartProxy
    let plot: CGRect
    let settings: ChartSettings

    var body: some View {
        if let gesture = settings.selection.gesture {
            gesture(proxy, AnyView(surface)).offset(x: plot.minX, y: plot.minY)
        } else if settings.selection.isAsked {
            if settings.scroll.axes.isEmpty {
                surface.gesture(drag).offset(x: plot.minX, y: plot.minY)
            } else {
                // A scrolled chart selects after a rest of the finger, so that a swipe still scrolls.
                surface.gesture(held).offset(x: plot.minX, y: plot.minY)
            }
        }
    }

    private var surface: some View {
        Color.clear.frame(width: plot.width, height: plot.height).contentShape(Rectangle())
    }

    private var drag: some Gesture {
        DragGesture(minimumDistance: 0)
            .onChanged { choose($0.startLocation, $0.location) }
            .onEnded { _ in clear() }
    }

    private var held: some Gesture {
        LongPressGesture(minimumDuration: 0.25)
            .sequenced(before: DragGesture(minimumDistance: 0))
            .onChanged { value in
                if case .second(_, let drag?) = value { choose(drag.startLocation, drag.location) }
            }
            .onEnded { _ in clear() }
    }

    private func choose(_ start: CGPoint, _ now: CGPoint) {
        proxy.selectXValue(at: now.x)
        proxy.selectYValue(at: now.y)
        if start != now {
            proxy.selectXRange(from: start.x, to: now.x)
            proxy.selectYRange(from: start.y, to: now.y)
        }
        if settings.selection.angle != nil { proxy.selectAngleValue(at: proxy.angle(at: now)) }
    }

    private func clear() {
        let selection = settings.selection
        selection.x?(nil)
        selection.y?(nil)
        selection.angle?(nil)
        selection.xRange?(nil, nil)
        selection.yRange?(nil, nil)
    }
}
