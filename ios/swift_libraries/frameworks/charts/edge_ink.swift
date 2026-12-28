// Fills level and upright rectangles with the shades Apple gives the pixels their edges only partly cover.
//
// Used by plot_layer.swift for bars, rectangle marks, grid lines and ticks.
// Uses SwiftUI's GraphicsContext; a rectangle on whole pixels is filled as it is.
//
// Main parts, in order: a stretch of pixels along one side, the rectangle, the line, the grid's ink.

import Foundation
import SwiftUI
import UIKit

/// Pixels in a row that get the same share of the ink, counted in whole pixels.
private struct Stretch {
    var start: CGFloat
    var length: CGFloat
    var ink: CGFloat
}

/// The ink of a pixel that an edge covers by `share`: Apple eases it in and out.
private func eased(_ share: CGFloat) -> CGFloat {
    let part = min(max(share, 0), 1)
    return part * part * (3 - 2 * part)
}

/// The stretches from `low` to `high`, both in pixels, their partly covered ends inked by `ink`.
private func stretches(_ low: CGFloat, _ high: CGFloat, _ ink: (CGFloat) -> CGFloat) -> [Stretch] {
    // A hair from a whole pixel is that pixel: places come out of divisions.
    let first = (low + 0.001).rounded(.down), last = (high - 0.001).rounded(.up)
    if last - first <= 1 { return [Stretch(start: first, length: 1, ink: ink(high - low))] }
    var result: [Stretch] = []
    var start = first, end = last
    if low - first > 0.001 {
        result.append(Stretch(start: first, length: 1, ink: ink(first + 1 - low)))
        start += 1
    }
    if last - high > 0.001 {
        result.append(Stretch(start: last - 1, length: 1, ink: ink(high - last + 1)))
        end -= 1
    }
    if end > start { result.append(Stretch(start: start, length: end - start, ink: 1)) }
    return result
}

/// A line thinner than a pixel is drawn a pixel wide at that share of the ink, split between the two
/// pixels it lies over. One whose middle is a pixel's middle fills that pixel.
private func thinStretches(middle: CGFloat, width: CGFloat) -> [Stretch] {
    let pixel = middle.rounded(.down)
    if abs(middle - pixel - 0.5) < 0.01 { return [Stretch(start: pixel, length: 1, ink: 1)] }
    let first = (middle - 0.5).rounded(.down)
    let over = middle - 0.5 - first
    return [
        Stretch(start: first, length: 1, ink: width * (1 - over)),
        Stretch(start: first + 1, length: 1, ink: width * over),
    ]
}

extension GraphicsContext {
    /// How far the context is moved, when it is only moved; nil when it is also turned or stretched.
    private var movedBy: CGPoint? {
        let matrix = transform
        guard matrix.a == 1, matrix.b == 0, matrix.c == 0, matrix.d == 1 else { return nil }
        return CGPoint(x: matrix.tx, y: matrix.ty)
    }

    /// Fills each crossing of the stretches with its share of the ink.
    private func fill(_ across: [Stretch], _ down: [Stretch], with shading: Shading, pixels: CGFloat, by: CGPoint) {
        guard let left = across.map(\.start).min(), let top = down.map(\.start).min(),
              let right = across.map({ $0.start + $0.length }).max(),
              let bottom = down.map({ $0.start + $0.length }).max() else { return }
        func points(_ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat) -> Path {
            return Path(CGRect(x: x / pixels - by.x, y: y / pixels - by.y,
                               width: width / pixels, height: height / pixels))
        }
        // The same path each time, so that a gradient runs across the whole and not across each piece.
        let whole = points(left, top, right - left, bottom - top)
        for column in across where column.ink > 0.002 {
            for row in down where row.ink > 0.002 {
                var piece = self
                piece.clip(to: points(column.start, row.start, column.length, row.length))
                piece.opacity *= Double(column.ink * row.ink)
                piece.fill(whole, with: shading)
            }
        }
    }

    /// Fills a level or upright rectangle as Apple does.
    ///
    /// - Parameter isClipped: whether Apple also clips it to its own outline, which eases its edges twice.
    func fill(upright rectangle: CGRect, with shading: Shading, isClipped: Bool) {
        let pixels = environment.displayScale
        guard let by = movedBy, pixels > 0 else { return fill(Path(rectangle), with: shading) }
        let left = (rectangle.minX + by.x) * pixels, right = (rectangle.maxX + by.x) * pixels
        let top = (rectangle.minY + by.y) * pixels, bottom = (rectangle.maxY + by.y) * pixels
        if [left, right, top, bottom].allSatisfy({ abs($0 - $0.rounded()) <= 0.001 }) {
            return fill(Path(rectangle), with: shading)
        }
        func ink(_ share: CGFloat) -> CGFloat {
            let once = eased(share)
            return isClipped ? once * once : once
        }
        fill(stretches(left, right, ink), stretches(top, bottom, ink), with: shading, pixels: pixels, by: by)
    }

    /// Strokes a level or upright line with flat ends, such as a grid line or a tick.
    ///
    /// - Parameter isDown: whether the line runs down rather than across.
    func stroke(straight line: Path, isDown: Bool, with shading: Shading, style: StrokeStyle) {
        let pixels = environment.displayScale
        let repeated = style.dash.reduce(0, +)
        // Dashes finer than a pixel are left to the usual stroke.
        guard let by = movedBy, pixels > 0, style.lineCap == .butt, style.dash.isEmpty || repeated * pixels >= 1
        else { return stroke(line, with: shading, style: style) }
        let bounds = line.boundingRect
        let length = isDown ? bounds.height : bounds.width
        let middle = (isDown ? bounds.midX + by.x : bounds.midY + by.y) * pixels
        let width = style.lineWidth * pixels
        let across = width < 1
            ? thinStretches(middle: middle, width: width)
            : stretches(middle - width / 2, middle + width / 2, eased)
        let start = (isDown ? bounds.minY + by.y : bounds.minX + by.x) * pixels
        for (from, to) in dashes(length, style) {
            let along = stretches(start + from * pixels, start + to * pixels, eased)
            fill(isDown ? across : along, isDown ? along : across, with: shading, pixels: pixels, by: by)
        }
    }
}

/// The drawn parts of a line of this length, as distances from its start.
private func dashes(_ length: CGFloat, _ style: StrokeStyle) -> [(CGFloat, CGFloat)] {
    let repeated = style.dash.reduce(0, +)
    guard length > 0 else { return [] }
    guard repeated > 0 else { return [(0, length)] }
    var result: [(CGFloat, CGFloat)] = []
    var place = -style.dashPhase.truncatingRemainder(dividingBy: repeated)
    var number = 0
    while place < length {
        let next = place + style.dash[number % style.dash.count]
        if number % 2 == 0, next > 0 { result.append((max(place, 0), min(next, length))) }
        place = next
        number += 1
    }
    return result
}

/// The ink of grid lines and ticks: the separator, in light a shade darker than UIKit's, as Apple's charts draw it.
struct GridInk: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> Color {
        if environment.colorScheme == .dark { return Color(uiColor: .separator) }
        return Color(.sRGB, red: 60.0 / 255, green: 60.0 / 255, blue: 67.0 / 255, opacity: 76.0 / 255)
    }
}
