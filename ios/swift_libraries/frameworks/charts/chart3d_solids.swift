// Draws what is in a 3D chart's cube, the far things first: points, rectangles, rules and surfaces.
//
// Used by the scene of chart3d_scene.swift.
// Uses the styles of chart3d_styles.swift.
//
// Main parts, in order: the pieces and their order, symbols, rectangles and rules, surfaces.

import Foundation
import SwiftUI
import simd

/// One flat piece on the screen and how far from the viewer it is.
private struct Piece {
    var depth: Double
    var draw: (GraphicsContext) -> Void
    var opacity = 1.0
}

/// The colours of a surface coloured by height.
private let heightColors: [Color] = [.blue, .teal, .green, .yellow, .orange, .red]

extension Chart3DScene {
    func drawSolids(_ context: GraphicsContext) {
        var pieces: [Piece] = []
        for solid in solids {
            let first = pieces.count
            defer {
                for index in first..<pieces.count { pieces[index].opacity = solid.opacity ?? 1 }
            }
            switch solid.kind {
            case .point: pieces.append(point(solid))
            case .rectangle: pieces.append(rectangle(solid))
            case .rule: pieces.append(rule(solid))
            case .surface: pieces += surface(solid)
            }
        }
        for piece in pieces.sorted(by: { $0.depth < $1.depth }) {
            var faded = context
            faded.opacity *= piece.opacity
            piece.draw(faded)
        }
    }

    private func spot(_ solid: Solid) -> Spot3D {
        return Spot3D(place(solid.x, x), place(solid.y, y), place(solid.z, z))
    }

    private func style(_ solid: Solid) -> AnyShapeStyle {
        if let value = solid.styleBy?.value { return looks.style(for: value) }
        return solid.style ?? AnyShapeStyle(TintShapeStyle())
    }

    /// Darkens a face the more it is turned from the light; a flat rendering leaves it as it is.
    private func shade(_ context: GraphicsContext, _ path: Path, _ corners: [Spot3D], _ solid: Solid) {
        guard settings.rendering.form != .flat, corners.count >= 3 else { return }
        let turned = corners.map { seen($0) }
        let normal = simd_cross(turned[1] - turned[0], turned[2] - turned[0])
        let length = simd_length(normal)
        guard length > 0 else { return }
        let light = simd_normalize(Spot3D(0.3, 0.6, 0.75))
        let lit = abs(simd_dot(normal / length, light))
        // Metal and polish make the difference between the lit and the unlit side stronger.
        let strength = 0.35 + 0.2 * (solid.metalness ?? 0) + 0.1 * (1 - (solid.roughness ?? 0.5))
        context.fill(path, with: .color(Color.black.opacity((1 - lit) * strength)))
    }

    private func point(_ solid: Solid) -> Piece {
        let center = spot(solid)
        let diameter = solid.size.map { max($0, 0).squareRoot() } ?? 10
        let look = style(solid)
        let form = solid.symbol ?? .sphere
        return Piece(depth: seen(center).z) { context in
            let at = screen(center)
            let box = CGRect(x: at.x - diameter / 2, y: at.y - diameter / 2, width: diameter, height: diameter)
            switch form {
            case .sphere:
                let ball = Path(ellipseIn: box)
                context.fill(ball, with: .style(look))
                if settings.rendering.form != .flat {
                    context.fill(ball, with: .radialGradient(
                        Gradient(colors: [Color.white.opacity(0.55), .clear, Color.black.opacity(0.3)]),
                        center: CGPoint(x: box.minX + diameter * 0.35, y: box.minY + diameter * 0.3),
                        startRadius: 0, endRadius: diameter * 0.8))
                }
            case .cube:
                cube(context, center, Double(diameter / 2 / unit), look, solid)
            case .cylinder, .cone:
                var body = Path()
                let cap = diameter * 0.18
                if form == .cone {
                    body.move(to: CGPoint(x: box.midX, y: box.minY))
                } else {
                    body.move(to: CGPoint(x: box.minX, y: box.minY + cap))
                    body.addQuadCurve(to: CGPoint(x: box.maxX, y: box.minY + cap),
                                      control: CGPoint(x: box.midX, y: box.minY - cap))
                }
                body.addLine(to: CGPoint(x: box.maxX, y: box.maxY - cap))
                body.addQuadCurve(to: CGPoint(x: box.minX, y: box.maxY - cap),
                                  control: CGPoint(x: box.midX, y: box.maxY + cap))
                body.closeSubpath()
                context.fill(body, with: .style(look))
            }
        }
    }

    private func cube(
        _ context: GraphicsContext, _ center: Spot3D, _ half: Double, _ look: AnyShapeStyle, _ solid: Solid
    ) {
        func turned(_ corner: Spot3D) -> Spot3D {
            guard let rotation = solid.rotation else { return center + corner }
            return center + rotation.quaternion.act(corner)
        }
        var faces: [(corners: [Spot3D], depth: Double)] = []
        for axis in 0..<3 {
            for side in [-1.0, 1.0] {
                let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map { across, along in
                    var corner = Spot3D(0, 0, 0)
                    corner[axis] = side * half
                    corner[(axis + 1) % 3] = across * half
                    corner[(axis + 2) % 3] = along * half
                    return turned(corner)
                }
                faces.append((corners, corners.map { seen($0).z }.reduce(0, +)))
            }
        }
        // The three nearest faces are the ones that show.
        for face in faces.sorted(by: { $0.depth < $1.depth }).suffix(3) {
            let path = self.face(face.corners)
            context.fill(path, with: .style(look))
            shade(context, path, face.corners, solid)
        }
    }

    private func rectangle(_ solid: Solid) -> Piece {
        let center = spot(solid)
        let across = x.kind == .categories ? Double(x.bandLength) * 0.35 : 0.08
        let deep = z.kind == .categories ? Double(z.bandLength) * 0.35 : 0.08
        let corners = [(-across, -deep), (across, -deep), (across, deep), (-across, deep)].map {
            center + Spot3D($0.0, 0, $0.1)
        }
        let look = style(solid)
        return Piece(depth: seen(center).z) { context in
            let path = face(corners)
            context.fill(path, with: .style(look))
            shade(context, path, corners, solid)
        }
    }

    private func rule(_ solid: Solid) -> Piece {
        let top = spot(solid)
        let zero = y.kind == .numbers && y.low <= 0 && y.high >= 0 ? Double(y.place(number: 0)) : -1
        let foot = Spot3D(top.x, zero, top.z)
        let look = style(solid)
        return Piece(depth: seen((top + foot) / 2).z) { context in
            var path = Path()
            path.move(to: screen(foot))
            path.addLine(to: screen(top))
            context.stroke(path, with: .style(look), lineWidth: 2)
        }
    }

    private func surface(_ solid: Solid) -> [Piece] {
        guard let function = solid.function else { return [] }
        let count = 32
        var spots: [Spot3D?] = []
        var heights: [Double] = []
        for row in 0...count {
            for column in 0...count {
                let across = x.low + (x.high - x.low) * Double(column) / Double(count)
                let deep = z.low + (z.high - z.low) * Double(row) / Double(count)
                let height = function(across, deep)
                heights.append(height)
                spots.append(height.isFinite ? Spot3D(
                    Double(x.place(number: across)), Double(y.place(number: height)),
                    Double(z.place(number: deep))) : nil)
            }
        }
        var pieces: [Piece] = []
        for row in 0..<count {
            for column in 0..<count {
                let first = row * (count + 1) + column
                let around = [first, first + 1, first + count + 2, first + count + 1]
                let corners = around.compactMap { spots[$0] }
                guard corners.count == 4 else { continue }
                let height = around.map { heights[$0] }.reduce(0, +) / 4
                let depth = corners.map { seen($0).z }.reduce(0, +) / 4
                let look = surfaceLook(solid, height, corners)
                pieces.append(Piece(depth: depth) { context in
                    let path = face(corners)
                    context.fill(path, with: .style(look))
                    // A hair's width of the same colour closes the seams between the pieces.
                    context.stroke(path, with: .style(look), lineWidth: 0.5)
                    shade(context, path, corners, solid)
                })
            }
        }
        return pieces
    }

    private func surfaceLook(_ solid: Solid, _ height: Double, _ corners: [Spot3D]) -> AnyShapeStyle {
        if solid.style != nil || solid.styleBy != nil { return style(solid) }
        let chosen = solid.surfaceStyle
        if chosen?.isByNormal == true {
            let normal = simd_cross(corners[3] - corners[0], corners[1] - corners[0])
            let length = simd_length(normal)
            let way = length > 0 ? normal / length : Spot3D(0, 1, 0)
            return AnyShapeStyle(Color(red: way.x * 0.5 + 0.5, green: way.y * 0.5 + 0.5, blue: way.z * 0.5 + 0.5))
        }
        var low = y.low, high = y.high
        if let range = chosen?.range { (low, high) = (Double(range.lowerBound), Double(range.upperBound)) }
        let share = high > low ? min(max((height - low) / (high - low), 0), 1) : 0.5
        var stops = chosen?.gradient?.stops ?? []
        if stops.isEmpty {
            stops = heightColors.enumerated().map {
                Gradient.Stop(color: $0.element, location: CGFloat($0.offset) / CGFloat(heightColors.count - 1))
            }
        }
        let at = CGFloat(share)
        guard let after = stops.firstIndex(where: { $0.location >= at }), after > 0 else {
            return AnyShapeStyle((at <= stops[0].location ? stops[0] : stops[stops.count - 1]).color)
        }
        let one = stops[after - 1], two = stops[after]
        let between = two.location > one.location ? (at - one.location) / (two.location - one.location) : 0
        return AnyShapeStyle(one.color.mix(with: two.color, by: Double(between)))
    }
}
