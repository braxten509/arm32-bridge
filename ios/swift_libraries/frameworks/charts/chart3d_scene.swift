// The cube of a 3D chart with its axes, and the projection of everything in it onto the screen.
//
// Used by the view of chart3d_view.swift.
// Uses the scales of place_scale.swift; the solids themselves are drawn by chart3d_solids.swift.
//
// Main parts, in order: the scales, projecting, the walls and their lines, the labels, the description.

import Accessibility
import Foundation
import SwiftUI
import simd

/// A place in the cube, which reaches from -1 to 1 each way: x to the right, y up, z to the viewer.
typealias Spot3D = SIMD3<Double>

struct Chart3DScene {
    var solids: [Solid]
    var settings: ChartSettings
    var size: CGSize
    var x: PlaceScale
    var y: PlaceScale
    var z: PlaceScale
    private let turn: Double
    private let tilt: Double
    var looks: LookScales

    init(solids: [Solid], settings: ChartSettings, pose: Chart3DPose, size: CGSize) {
        self.solids = solids
        self.settings = settings
        self.size = size
        turn = pose.turn
        tilt = pose.tilt
        var across = AxisFacts(), up = AxisFacts(), deep = AxisFacts()
        var styled: [MarkRecord] = []
        for solid in solids {
            if let channel = solid.x { across.add(channel) }
            if let channel = solid.y { up.add(channel) }
            if let channel = solid.z { deep.add(channel) }
            if let names = solid.names {
                across.label = across.label ?? names.x
                up.label = up.label ?? names.y
                deep.label = deep.label ?? names.z
            }
            var record = MarkRecord(.point)
            record.styleBy = solid.styleBy
            styled.append(record)
        }
        // A surface alone has no values to take the floor's size from.
        if solids.contains(where: { $0.function != nil }) {
            if across.values.isEmpty && settings.x.domain?.values == nil {
                across.add(number: -1)
                across.add(number: 1)
            }
            if deep.values.isEmpty && settings.z.domain?.values == nil {
                deep.add(number: -1)
                deep.add(number: 1)
            }
        }
        x = PlaceScale(across, settings.x)
        z = PlaceScale(deep, settings.z)
        (x.start, x.end, z.start, z.end) = (-1, 1, -1, 1)
        // The heights of surfaces are part of what the y axis shows.
        for solid in solids {
            guard let function = solid.function else { continue }
            for row in 0...16 {
                for column in 0...16 {
                    let height = function(
                        x.low + (x.high - x.low) * Double(column) / 16, z.low + (z.high - z.low) * Double(row) / 16)
                    if height.isFinite { up.add(number: height) }
                }
            }
        }
        y = PlaceScale(up, settings.y)
        (y.start, y.end) = (-1, 1)
        looks = LookScales(styled, settings)
    }

    // MARK: projecting

    /// Turns a spot of the cube the way it is seen.
    func seen(_ spot: Spot3D) -> Spot3D {
        let sinTurn: Double = Swift._sin(turn)
        let cosTurn: Double = Swift._cos(turn)
        let across = spot.x * cosTurn + spot.z * sinTurn
        let deep = -spot.x * sinTurn + spot.z * cosTurn
        let sinTilt: Double = Swift._sin(tilt)
        let cosTilt: Double = Swift._cos(tilt)
        return Spot3D(across, spot.y * cosTilt - deep * sinTilt, spot.y * sinTilt + deep * cosTilt)
    }

    /// Points for one unit of the cube, so that the cube fits however it is turned.
    var unit: CGFloat { max(min(size.width, size.height) / 2 - 24, 1) / 1.6 }

    func screen(_ spot: Spot3D) -> CGPoint {
        let turned = seen(spot)
        // A viewer five units away sees far things smaller.
        let shrink = settings.projection.form == .perspective ? 5 / (5 - turned.z) : 1
        return CGPoint(x: size.width / 2 + CGFloat(turned.x * shrink) * unit,
                       y: size.height / 2 - CGFloat(turned.y * shrink) * unit)
    }

    func face(_ corners: [Spot3D]) -> Path {
        var path = Path()
        for (index, corner) in corners.enumerated() {
            if index == 0 { path.move(to: screen(corner)) } else { path.addLine(to: screen(corner)) }
        }
        path.closeSubpath()
        return path
    }

    func place(_ value: Channel?, _ scale: PlaceScale) -> Double {
        return value.flatMap { scale.place($0.value) }.map { Double($0) } ?? 0
    }

    // MARK: walls, lines and labels

    func draw(_ context: GraphicsContext) {
        drawWalls(context)
        drawSolids(context)
        drawLabels(context)
    }

    /// The three faces of the cube that are behind what is in it, with the lines of their axes.
    private func drawWalls(_ context: GraphicsContext) {
        let scales = [x, y, z]
        let hidden = [settings.xAxis.hidden, settings.yAxis.hidden, settings.zAxis.hidden]
        for axis in 0..<3 {
            var normal = Spot3D(0, 0, 0)
            normal[axis] = 1
            let side: Double = seen(normal).z > 0 ? -1 : 1
            let first = (axis + 1) % 3, second = (axis + 2) % 3
            func spot(_ a: Double, _ b: Double) -> Spot3D {
                var result = Spot3D(0, 0, 0)
                result[axis] = side
                result[first] = a
                result[second] = b
                return result
            }
            context.fill(face([spot(-1, -1), spot(1, -1), spot(1, 1), spot(-1, 1)]),
                         with: .color(Color.gray.opacity(0.06)))
            for (along, other) in [(first, second), (second, first)] where hidden[along] != true {
                for value in scales[along].ticks(.automatic).values {
                    guard let place = scales[along].place(value) else { continue }
                    var path = Path()
                    let at = Double(place)
                    path.move(to: screen(along == first ? spot(at, -1) : spot(-1, at)))
                    path.addLine(to: screen(along == first ? spot(at, 1) : spot(1, at)))
                    context.stroke(path, with: .color(Color.gray.opacity(0.35)), lineWidth: 0.5)
                }
            }
        }
    }

    private func drawLabels(_ context: GraphicsContext) {
        let nearZ: Double = seen(Spot3D(0, 0, 1)).z >= 0 ? 1 : -1
        let nearX: Double = seen(Spot3D(1, 0, 0)).z >= 0 ? 1 : -1
        // The upright edge furthest to the left carries the heights.
        let edges: [(Double, Double)] = [(-1, -1), (-1, 1), (1, -1), (1, 1)]
        let left = edges.min { screen(Spot3D($0.0, 0, $0.1)).x < screen(Spot3D($1.0, 0, $1.1)).x } ?? (-1, 1)
        if settings.xAxis.hidden != true {
            labels(context, x, out: Spot3D(0, -0.18, 0.18 * nearZ)) { Spot3D($0, -1, nearZ) }
        }
        if settings.zAxis.hidden != true {
            labels(context, z, out: Spot3D(0.18 * nearX, -0.18, 0)) { Spot3D(nearX, -1, $0) }
        }
        if settings.yAxis.hidden != true {
            labels(context, y, out: Spot3D(0.18 * left.0, 0, 0.18 * left.1)) { Spot3D(left.0, $0, left.1) }
        }
    }

    private func labels(
        _ context: GraphicsContext, _ scale: PlaceScale, out: Spot3D, _ spot: (Double) -> Spot3D
    ) {
        let ticks = scale.ticks(.automatic)
        for value in ticks.values {
            guard let place = scale.place(value) else { continue }
            let text = Text(verbatim: scale.name(value, step: ticks.step)).font(.caption2)
                .foregroundStyle(.secondary)
            context.draw(text, at: screen(spot(Double(place)) + out), anchor: .center)
        }
        if let title = scale.label {
            context.draw(title.font(.caption), at: screen(spot(0) + out * 2.4), anchor: .center)
        }
    }

    var description: Chart3DDescription { Chart3DDescription(scene: self) }
}

struct Chart3DDescription: AXChartDescriptorRepresentable {
    let scene: Chart3DScene

    private func axis(_ scale: PlaceScale, _ fallback: String) -> any AXDataAxisDescriptor {
        let title = scale.label?._resolveText(in: EnvironmentValues()) ?? fallback
        if scale.kind == .categories {
            return AXCategoricalDataAxisDescriptor(title: title, categoryOrder: scale.categories)
        }
        return AXNumericDataAxisDescriptor(
            title: title, range: scale.low...max(scale.high, scale.low), gridlinePositions: []
        ) { PlotValue.number($0).name }
    }

    func makeChartDescriptor() -> AXChartDescriptor {
        let points = scene.solids.filter { $0.kind != .surface }.map { solid in
            AXDataPoint(
                x: solid.x?.value.name ?? "", y: solid.y?.value.number,
                additionalValues: [.category(solid.z?.value.name ?? "")])
        }
        return AXChartDescriptor(
            title: nil, summary: nil, xAxis: axis(scene.x, "x"),
            yAxis: axis(scene.y, "y") as? AXNumericDataAxisDescriptor, additionalAxes: [axis(scene.z, "z")],
            series: [AXDataSeriesDescriptor(name: "", isContinuous: false, dataPoints: points)])
    }
}
