// The three dimensional chart, where it is seen from and how a finger turns it.
//
// Used by programs. Uses the scene of chart3d_scene.swift, which does the drawing.
//
// Main parts, in order: pose, projection and rendering, the view modifiers, Chart3D.

import Foundation
import Spatial
import SwiftUI

/// Where a 3D chart is seen from: round to the side and up or down.
public struct Chart3DPose: Hashable {
    var turn: Double
    var tilt: Double

    public init(azimuth: Angle2D, inclination: Angle2D) {
        turn = azimuth.radians
        tilt = inclination.radians
    }

    init(turn: Double, tilt: Double) {
        self.turn = turn
        self.tilt = tilt
    }

    private static func degrees(_ turn: Double, _ tilt: Double) -> Chart3DPose {
        return Chart3DPose(turn: turn * .pi / 180, tilt: tilt * .pi / 180)
    }

    public static var `default`: Chart3DPose { degrees(-30, 15) }
    public static var front: Chart3DPose { degrees(0, 0) }
    public static var back: Chart3DPose { degrees(180, 0) }
    public static var top: Chart3DPose { degrees(0, 89.9) }
    public static var bottom: Chart3DPose { degrees(0, -89.9) }
    public static var left: Chart3DPose { degrees(90, 0) }
    public static var right: Chart3DPose { degrees(-90, 0) }
}

extension Chart3DPose {
    public var azimuth: Angle2D { Angle2D(radians: turn) }
    public var inclination: Angle2D { Angle2D(radians: tilt) }
}

public struct Chart3DCameraProjection: Hashable {
    enum Form { case orthographic, perspective, automatic }
    var form: Form

    public static var orthographic: Chart3DCameraProjection { .init(form: .orthographic) }
    public static var perspective: Chart3DCameraProjection { .init(form: .perspective) }
    public static var automatic: Chart3DCameraProjection { .init(form: .automatic) }
}

public struct Chart3DRenderingStyle: Hashable {
    enum Form { case automatic, flat, volumetric }
    var form: Form

    public static var automatic: Chart3DRenderingStyle { .init(form: .automatic) }
    public static var flat: Chart3DRenderingStyle { .init(form: .flat) }
    public static var volumetric: Chart3DRenderingStyle { .init(form: .volumetric) }
}

extension View {
    /// Shows the chart as the program's pose says, and lets a finger turn it, which the pose follows.
    nonisolated public func chart3DPose(_ pose: Binding<Chart3DPose>) -> some View {
        changingChart { $0.poseBinding = pose }
    }

    nonisolated public func chart3DPose(_ pose: Chart3DPose) -> some View {
        changingChart { $0.pose = pose }
    }

    nonisolated public func chart3DCameraProjection(
        _ projection: Chart3DCameraProjection = .automatic
    ) -> some View {
        changingChart { $0.projection = projection }
    }

    nonisolated public func chart3DRenderingStyle(_ style: Chart3DRenderingStyle) -> some View {
        changingChart { $0.rendering = style }
    }
}

/// A chart in a cube.
public struct Chart3D<Content: Chart3DContent>: View {
    let content: Content

    nonisolated public init(@Chart3DContentBuilder content: () -> Content) { self.content = content() }

    public var body: some View { Chart3DRoot(solids: solids(of: content)) }
}

extension Chart3D {
    nonisolated public init<Data: RandomAccessCollection, C: Chart3DContent>(
        _ data: Data, @Chart3DContentBuilder content: @escaping (Data.Element) -> C
    ) where Content == ForEach<Data, Data.Element.ID, C>, Data.Element: Identifiable {
        self.content = chartRows(data, id: \Data.Element.id, content: content)
    }

    nonisolated public init<Data: RandomAccessCollection, ID: Hashable, C: Chart3DContent>(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @Chart3DContentBuilder content: @escaping (Data.Element) -> C
    ) where Content == ForEach<Data, ID, C> {
        self.content = chartRows(data, id: id, content: content)
    }
}

extension Chart3D: @unchecked Sendable {}

private struct Chart3DRoot: View {
    let solids: [Solid]
    @Environment(\.chartSettings) private var settings
    /// The pose when the finger came down.
    @State private var grabbed: Chart3DPose?

    var body: some View {
        let pose = settings.poseBinding?.wrappedValue ?? settings.pose
        GeometryReader { geometry in
            let scene = Chart3DScene(solids: solids, settings: settings, pose: pose, size: geometry.size)
            let canvas = Canvas { context, _ in scene.draw(context) }
                .accessibilityChartDescriptor(scene.description)
            if settings.poseBinding != nil {
                canvas.contentShape(Rectangle()).gesture(turning(from: pose))
            } else {
                canvas
            }
        }
        .frame(idealWidth: 300, idealHeight: 300)
    }

    private func turning(from pose: Chart3DPose) -> some Gesture {
        DragGesture(minimumDistance: 4)
            .onChanged { value in
                let start = grabbed ?? pose
                grabbed = start
                // A hundred points of the finger are one radian.
                let tilt = start.tilt + Double(value.translation.height) / 100
                settings.poseBinding?.wrappedValue = Chart3DPose(
                    turn: start.turn + Double(value.translation.width) / 100,
                    tilt: min(max(tilt, -.pi / 2), .pi / 2))
            }
            .onEnded { _ in grabbed = nil }
    }
}
