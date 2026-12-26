// The few sums with rectangles and flat transforms that the rest of this library needs.
//
// Used by nearly every file here. The library is built without Apple's own additions to these types,
// as programs may bring none along.
//
// Main parts, in order: transforms, and rectangles.

import CoreGraphics

extension CGAffineTransform {
    init(moving x: CGFloat, _ y: CGFloat) { self.init(a: 1, b: 0, c: 0, d: 1, tx: x, ty: y) }
    init(stretching x: CGFloat, _ y: CGFloat) { self.init(a: x, b: 0, c: 0, d: y, tx: 0, ty: 0) }
    init(turning angle: Double) {
        let (sine, cosine) = (CGFloat(SwiftUI.sine(angle)), CGFloat(SwiftUI.cosine(angle)))
        self.init(a: cosine, b: sine, c: -sine, d: cosine, tx: 0, ty: 0)
    }

    /// This one, then `next`.
    func then(_ next: CGAffineTransform) -> CGAffineTransform {
        return CGAffineTransform(
            a: a * next.a + b * next.c, b: a * next.b + b * next.d, c: c * next.a + d * next.c,
            d: c * next.b + d * next.d, tx: tx * next.a + ty * next.c + next.tx,
            ty: tx * next.b + ty * next.d + next.ty)
    }

    /// The way back, or this one itself if there is none.
    var back: CGAffineTransform {
        let whole = a * d - b * c
        guard whole != 0 else { return self }
        return CGAffineTransform(
            a: d / whole, b: -b / whole, c: -c / whole, d: a / whole, tx: (c * ty - d * tx) / whole,
            ty: (b * tx - a * ty) / whole)
    }

    func moved(_ point: CGPoint) -> CGPoint {
        return CGPoint(x: a * point.x + c * point.y + tx, y: b * point.x + d * point.y + ty)
    }
}

extension CGRect {
    init(_ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat) {
        self.init(origin: CGPoint(x: x, y: y), size: CGSize(width: width, height: height))
    }
    var left: CGFloat { return origin.x }
    var top: CGFloat { return origin.y }
    var right: CGFloat { return origin.x + size.width }
    var bottom: CGFloat { return origin.y + size.height }
    var middle: CGPoint { return CGPoint(x: origin.x + size.width / 2, y: origin.y + size.height / 2) }

    func moved(_ x: CGFloat, _ y: CGFloat) -> CGRect { return CGRect(left + x, top + y, size.width, size.height) }

    /// The smallest rectangle around this one, once each corner is moved.
    func moved(by transform: ProjectionTransform) -> CGRect {
        let corners = [(left, top), (right, top), (left, bottom), (right, bottom)].map {
            transform.moved(CGPoint(x: $0.0, y: $0.1))
        }
        let (xs, ys) = (corners.map { $0.x }, corners.map { $0.y })
        guard let x = xs.min(), let y = ys.min(), let endX = xs.max(), let endY = ys.max() else { return self }
        return CGRect(x, y, endX - x, endY - y)
    }

    func holds(_ point: CGPoint) -> Bool {
        return point.x >= left && point.x < right && point.y >= top && point.y < bottom
    }
}
