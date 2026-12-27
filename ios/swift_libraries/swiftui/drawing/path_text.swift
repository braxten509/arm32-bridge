// Turns outlines into text and reads them back.
//
// Used by Path's string conversion.
// Uses the Core Graphics points collected by Path.
//
// Main parts, in order: writing commands and reading commands.

import CoreGraphics
import Darwin

private let pathNumberBufferSize = 64

extension Path {
    public var description: String {
        var words: [String] = []
        var hasSubpath = false
        func write(_ point: CGPoint) {
            words.append(formatPathNumber(point.x))
            words.append(formatPathNumber(point.y))
        }
        forEach { element in
            switch element {
            case let .move(point):
                hasSubpath = true
                write(point)
                words.append("m")
            case let .line(point):
                guard hasSubpath else { return }
                write(point)
                words.append("l")
            case let .quadCurve(point, control):
                guard hasSubpath else { return }
                write(control)
                write(point)
                words.append("q")
            case let .curve(point, first, second):
                guard hasSubpath else { return }
                write(first)
                write(second)
                write(point)
                words.append("c")
            case .closeSubpath:
                guard hasSubpath else { return }
                words.append("h")
            }
        }
        return words.joined(separator: " ")
    }

    public init?(_ string: String) {
        let outline = CGMutablePath()
        var numbers: [CGFloat] = []
        func point(_ index: Int) -> CGPoint { return CGPoint(x: numbers[index], y: numbers[index + 1]) }
        for word in string.split(whereSeparator: { $0.isWhitespace }) {
            if let number = Double(word), number.isFinite {
                guard numbers.count < 6 else { return nil }
                numbers.append(CGFloat(number))
                continue
            }
            switch (word, numbers.count) {
            case ("m", 2): outline.move(to: point(0))
            case ("l", 2): outline.addLine(to: point(0))
            case ("q", 4): outline.addQuadCurve(to: point(2), control: point(0))
            case ("c", 6): outline.addCurve(to: point(4), control1: point(0), control2: point(2))
            case ("h", 0): outline.closeSubpath()
            default: return nil
            }
            numbers.removeAll(keepingCapacity: true)
        }
        self.init(outline)
    }
}

private func formatPathNumber(_ value: CGFloat) -> String {
    let number = value == 0 ? 0.0 : Double(value)
    var buffer = [CChar](repeating: 0, count: pathNumberBufferSize)
    _ = buffer.withUnsafeMutableBufferPointer { storage in
        withVaList([number]) { arguments in
            vsnprintf(storage.baseAddress, storage.count, "%g", arguments)
        }
    }
    return String(cString: buffer)
}
