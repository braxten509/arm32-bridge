// The outline of a sector of a pie or a ring, with its insets and rounded corners.
//
// Used by the mark geometry and the chart proxy.
// Uses nothing else of this library.
//
// Main parts, in order: the outline, angles.

import Foundation
import SwiftUI

/// Angles are counted in radians from twelve o'clock, clockwise.
func sectorPath(
    center: CGPoint, inner: CGFloat, outer: CGFloat, from: CGFloat, to: CGFloat, inset: CGFloat,
    corner: CGFloat, roundsTip: Bool = false
) -> Path {
    var path = Path()
    let sweep = to - from
    guard outer > 0, sweep > 1e-6 else { return path }
    if sweep >= 2 * .pi - 1e-6 {
        path.addEllipse(in: CGRect(x: center.x - outer, y: center.y - outer, width: 2 * outer, height: 2 * outer))
        if inner > 0 {
            // A second circle run the other way round leaves the hole.
            path.addArc(center: center, radius: inner, startAngle: .zero, endAngle: .radians(2 * .pi),
                        clockwise: true)
        }
        return path
    }
    func point(_ radius: CGFloat, _ angle: CGFloat) -> CGPoint {
        return CGPoint(x: center.x + radius * sin(angle), y: center.y - radius * cos(angle))
    }
    /// SwiftUI counts from three o'clock.
    func drawn(_ angle: CGFloat) -> Angle { .radians(Double(angle - .pi / 2)) }
    /// How far around a circle a length of so many points reaches.
    func reach(_ length: CGFloat, _ radius: CGFloat) -> CGFloat {
        return radius > 0 ? asin(min(max(length / radius, -1), 1)) : 0
    }

    let round = max(0, min(corner, (outer - inner) / 2, outer * sin(min(sweep, .pi) / 2) / 2))
    let outerInset = reach(inset, outer), innerInset = reach(inset, inner)
    let outerFrom = from + outerInset, outerTo = to - outerInset
    guard outerTo > outerFrom else { return path }

    let outerCentre = outer - round
    let outerTurn = reach(round + inset, outerCentre) - outerInset
    path.addArc(center: center, radius: outer, startAngle: drawn(outerFrom + max(outerTurn, 0)),
                endAngle: drawn(outerTo - max(outerTurn, 0)), clockwise: false)
    if round > 0 {
        let centre = point(outerCentre, to - reach(round + inset, outerCentre))
        let turned = to - reach(round + inset, outerCentre)
        path.addArc(center: centre, radius: round, startAngle: drawn(turned), endAngle: drawn(turned + .pi / 2),
                    clockwise: false)
    }

    let innerFrom = from + innerInset, innerTo = to - innerInset
    if inner > 0 && innerTo > innerFrom {
        let ring = inner + round
        if round > 0 {
            let turned = to - reach(round + inset, ring)
            path.addArc(center: point(ring, turned), radius: round, startAngle: drawn(turned + .pi / 2),
                        endAngle: drawn(turned + .pi), clockwise: false)
        }
        let innerTurn = max(reach(round + inset, ring) - innerInset, 0)
        path.addArc(center: center, radius: inner, startAngle: drawn(innerTo - innerTurn),
                    endAngle: drawn(innerFrom + innerTurn), clockwise: true)
        if round > 0 {
            let turned = from + reach(round + inset, ring)
            path.addArc(center: point(ring, turned), radius: round, startAngle: drawn(turned + .pi),
                        endAngle: drawn(turned + 3 * .pi / 2), clockwise: false)
        }
    } else {
        // The two straight edges meet on the middle line, as far out as the inset asks.
        let half = sweep / 2
        let distance = half < .pi / 2 && inset > 0 ? min(inset / sin(half), outer) : (inset > 0 ? inset : 0)
        if roundsTip && round > 0 && half < .pi / 2 {
            path.addArc(tangent1End: point(distance, from + half), tangent2End: point(outer, innerFrom), radius: round)
        } else {
            path.addLine(to: point(distance, from + half))
        }
    }

    if round > 0 {
        let turned = from + reach(round + inset, outerCentre)
        path.addArc(center: point(outerCentre, turned), radius: round, startAngle: drawn(turned - .pi / 2),
                    endAngle: drawn(turned), clockwise: false)
    }
    path.closeSubpath()
    return path
}

/// The angle of a point around a centre, from twelve o'clock clockwise.
func angleAround(_ center: CGPoint, _ point: CGPoint) -> CGFloat {
    let angle = atan2(point.x - center.x, center.y - point.y)
    return angle < 0 ? angle + 2 * .pi : angle
}
