// Runs a path through the points of a line or an area in the asked way.
//
// Used by the mark geometry.
// Uses InterpolationMethod of mark_values.swift.
//
// Main parts, in order: adding a run of points, straight and stepped runs, curved runs.

import Foundation
import SwiftUI

/// Adds the run through the points to a path that may already stand at its first point.
///
/// - Parameter across: whether the points follow each other from top to bottom rather than left to right.
func addRun(
    _ points: [CGPoint], to path: inout Path, _ method: InterpolationMethod?, across: Bool, starts: Bool
) {
    guard let first = points.first else { return }
    if starts { path.move(to: first) } else { path.addLine(to: first) }
    guard points.count > 1 else { return }
    switch method?.storage ?? .linear {
    case .linear:
        for point in points.dropFirst() { path.addLine(to: point) }
    case .step(let transition):
        for (before, after) in zip(points, points.dropFirst()) {
            if across {
                let turn = before.y + (after.y - before.y) * transition
                path.addLine(to: CGPoint(x: before.x, y: turn))
                path.addLine(to: CGPoint(x: after.x, y: turn))
            } else {
                let turn = before.x + (after.x - before.x) * transition
                path.addLine(to: CGPoint(x: turn, y: before.y))
                path.addLine(to: CGPoint(x: turn, y: after.y))
            }
            path.addLine(to: after)
        }
    case .cardinal(let tension):
        let share = (1 - tension) / 6
        for index in 0..<points.count - 1 {
            let earlier = points[max(index - 1, 0)], start = points[index], end = points[index + 1]
            let later = points[min(index + 2, points.count - 1)]
            path.addCurve(
                to: end,
                control1: CGPoint(x: start.x + (end.x - earlier.x) * share, y: start.y + (end.y - earlier.y) * share),
                control2: CGPoint(x: end.x - (later.x - start.x) * share, y: end.y - (later.y - start.y) * share))
        }
    case .catmullRom(let alpha):
        for index in 0..<points.count - 1 {
            let earlier = points[max(index - 1, 0)], start = points[index], end = points[index + 1]
            let later = points[min(index + 2, points.count - 1)]
            let (first, second) = catmullRomControls(earlier, start, end, later, alpha)
            path.addCurve(to: end, control1: first, control2: second)
        }
    case .monotone:
        addMonotone(points, to: &path, across: across)
    }
}

private func catmullRomControls(
    _ earlier: CGPoint, _ start: CGPoint, _ end: CGPoint, _ later: CGPoint, _ alpha: CGFloat
) -> (CGPoint, CGPoint) {
    func length(_ from: CGPoint, _ to: CGPoint) -> CGFloat { pow(hypot(to.x - from.x, to.y - from.y), alpha) }
    let before = length(earlier, start), between = length(start, end), after = length(end, later)
    var first = start, second = end
    if before > 1e-6 {
        let whole = 3 * before * (before + between)
        let middle = 2 * before * before + 3 * before * between + between * between
        first = CGPoint(x: (before * before * end.x - between * between * earlier.x + middle * start.x) / whole,
                        y: (before * before * end.y - between * between * earlier.y + middle * start.y) / whole)
    }
    if after > 1e-6 {
        let whole = 3 * after * (after + between)
        let middle = 2 * after * after + 3 * after * between + between * between
        second = CGPoint(x: (after * after * start.x - between * between * later.x + middle * end.x) / whole,
                         y: (after * after * start.y - between * between * later.y + middle * end.y) / whole)
    }
    return (first, second)
}

/// A curve that never turns back between two points (Fritsch and Carlson).
private func addMonotone(_ points: [CGPoint], to path: inout Path, across: Bool) {
    func flipped(_ point: CGPoint) -> CGPoint { across ? CGPoint(x: point.y, y: point.x) : point }
    let run = points.map(flipped)
    let slopes: [CGFloat] = zip(run, run.dropFirst()).map { before, after in
        after.x == before.x ? 0 : (after.y - before.y) / (after.x - before.x)
    }
    var tangents = [CGFloat](repeating: 0, count: run.count)
    tangents[0] = slopes[0]
    tangents[run.count - 1] = slopes[slopes.count - 1]
    for index in 1..<max(run.count - 1, 1) where index < run.count - 1 {
        let before = slopes[index - 1], after = slopes[index]
        tangents[index] = before * after <= 0 ? 0 : (before + after) / 2
    }
    for index in slopes.indices {
        if slopes[index] == 0 {
            tangents[index] = 0
            tangents[index + 1] = 0
            continue
        }
        let entry = tangents[index] / slopes[index], exit = tangents[index + 1] / slopes[index]
        let size = entry * entry + exit * exit
        if size > 9 {
            let share = 3 / size.squareRoot()
            tangents[index] = share * entry * slopes[index]
            tangents[index + 1] = share * exit * slopes[index]
        }
    }
    for index in 0..<run.count - 1 {
        let before = run[index], after = run[index + 1]
        let third = (after.x - before.x) / 3
        path.addCurve(
            to: flipped(after),
            control1: flipped(CGPoint(x: before.x + third, y: before.y + tangents[index] * third)),
            control2: flipped(CGPoint(x: after.x - third, y: after.y - tangents[index + 1] * third)))
    }
}
