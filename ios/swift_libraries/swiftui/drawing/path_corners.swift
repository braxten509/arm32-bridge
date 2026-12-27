// Gives rounded rectangles their corners and keeps the corner sizes in reading order.
//
// Used by paths and rectangular shapes.
// Uses Core Graphics to keep the outline in curves.
//
// Main parts, in order: corner styles, corner sizes, and the rounded outline.

import CoreGraphics

private let circularCornerControl: CGFloat = 0.4477152502
private let continuousCornerReach: CGFloat = 1.528665
private let continuousFirstControl: CGFloat = 1.088492 / continuousCornerReach
private let continuousSecondControl: CGFloat = 0.868407 / continuousCornerReach
private let continuousMiddlePointAlong: CGFloat = 0.631494 / continuousCornerReach
private let continuousMiddlePointAcross: CGFloat = 0.074911 / continuousCornerReach
private let continuousArcControlAlong: CGFloat = 0.372824 / continuousCornerReach
private let continuousArcControlAcross: CGFloat = 0.169060 / continuousCornerReach

public enum RoundedCornerStyle: Hashable, Sendable {
    case circular
    case continuous
}

extension Edge {
    public enum Corner: Int8, Hashable, CaseIterable, Sendable {
        case topLeading, topTrailing, bottomLeading, bottomTrailing

        public struct Set: OptionSet, Hashable, Sendable {
            public let rawValue: Int8
            public init(rawValue: Int8) { self.rawValue = rawValue }
            public init(_ corner: Corner) { self.init(rawValue: 1 << corner.rawValue) }
            public func contains(_ corner: Corner) -> Bool { return contains(Self(corner)) }
            public static let none: Set = []
            public static let topLeading = Set(Corner.topLeading)
            public static let topTrailing = Set(Corner.topTrailing)
            public static let bottomLeading = Set(Corner.bottomLeading)
            public static let bottomTrailing = Set(Corner.bottomTrailing)
            public static let top: Set = [.topLeading, .topTrailing]
            public static let bottom: Set = [.bottomLeading, .bottomTrailing]
            public static let leading: Set = [.topLeading, .bottomLeading]
            public static let trailing: Set = [.topTrailing, .bottomTrailing]
            public static let all: Set = [.top, .bottom]

            public var debugDescription: String {
                let names = Corner.allCases.filter { contains($0) }.map { $0.debugDescription }
                return "[\(names.joined(separator: ", "))]"
            }
        }

        public var debugDescription: String {
            switch self {
            case .topLeading: return "topLeading"
            case .topTrailing: return "topTrailing"
            case .bottomLeading: return "bottomLeading"
            case .bottomTrailing: return "bottomTrailing"
            }
        }
    }
}

@frozen
public struct RectangleCornerRadii: Equatable, Animatable, Sendable {
    @usableFromInline package var topLeft: CGFloat
    @usableFromInline package var topRight: CGFloat
    @usableFromInline package var bottomRight: CGFloat
    @usableFromInline package var bottomLeft: CGFloat

    @usableFromInline
    package init(topLeft: CGFloat, topRight: CGFloat, bottomRight: CGFloat, bottomLeft: CGFloat) {
        (self.topLeft, self.topRight, self.bottomRight, self.bottomLeft) = (topLeft, topRight, bottomRight, bottomLeft)
    }

    public init(
        topLeading: CGFloat = 0, bottomLeading: CGFloat = 0, bottomTrailing: CGFloat = 0, topTrailing: CGFloat = 0
    ) {
        self.init(topLeft: topLeading, topRight: topTrailing, bottomRight: bottomTrailing, bottomLeft: bottomLeading)
    }

    public var topLeading: CGFloat {
        get { return topLeft }
        set { topLeft = newValue }
    }
    public var topTrailing: CGFloat {
        get { return topRight }
        set { topRight = newValue }
    }
    public var bottomLeading: CGFloat {
        get { return bottomLeft }
        set { bottomLeft = newValue }
    }
    public var bottomTrailing: CGFloat {
        get { return bottomRight }
        set { bottomRight = newValue }
    }

    public subscript(corner: Edge.Corner) -> CGFloat {
        switch corner {
        case .topLeading: return topLeft
        case .topTrailing: return topRight
        case .bottomLeading: return bottomLeft
        case .bottomTrailing: return bottomRight
        }
    }

    public typealias AnimatableData = AnimatablePair<AnimatablePair<CGFloat, CGFloat>, AnimatablePair<CGFloat, CGFloat>>
    public var animatableData: AnimatableData {
        get { return .init(.init(topLeft, topRight), .init(bottomRight, bottomLeft)) }
        set {
            (topLeft, topRight) = (newValue.first.first, newValue.first.second)
            (bottomRight, bottomLeft) = (newValue.second.first, newValue.second.second)
        }
    }
}

struct CornerSizes: Equatable {
    let sizes: [CGSize]

    init(_ size: CGSize) { sizes = Array(repeating: size, count: 4) }
    init(_ radii: RectangleCornerRadii) {
        sizes = [radii.topLeft, radii.topRight, radii.bottomRight, radii.bottomLeft].map {
            CGSize(width: $0, height: $0)
        }
    }

    func outline(_ rect: CGRect, _ style: RoundedCornerStyle) -> CGPath {
        let outline = CGMutablePath()
        guard rect.size.width >= 0, rect.size.height >= 0 else { return outline }
        let reach: CGFloat = style == .continuous ? continuousCornerReach : 1
        let widths = sizes.map { max(0, $0.width) * reach }
        let heights = sizes.map { max(0, $0.height) * reach }
        let largestWidth = max(widths[0] + widths[1], widths[2] + widths[3])
        let largestHeight = max(heights[0] + heights[3], heights[1] + heights[2])
        let factor = min(
            1, largestWidth > 0 ? rect.size.width / largestWidth : 1,
            largestHeight > 0 ? rect.size.height / largestHeight : 1)
        let vertices = [
            CGPoint(x: rect.left, y: rect.top), CGPoint(x: rect.right, y: rect.top),
            CGPoint(x: rect.right, y: rect.bottom), CGPoint(x: rect.left, y: rect.bottom),
        ]
        let horizontalSigns: [CGFloat] = [1, -1, -1, 1]
        let verticalSigns: [CGFloat] = [1, 1, -1, -1]
        let cornerOrder = [2, 3, 0, 1]
        outline.move(to: CGPoint(x: rect.right, y: (rect.top + rect.bottom) / 2))
        for index in cornerOrder {
            let vertex = vertices[index]
            let width = widths[index] * horizontalSigns[index] * factor
            let height = heights[index] * verticalSigns[index] * factor
            let entersVertically = index.isMultiple(of: 2)
            func point(_ alongEnter: CGFloat, _ alongExit: CGFloat) -> CGPoint {
                let (horizontal, vertical) = entersVertically ? (alongExit, alongEnter) : (alongEnter, alongExit)
                return CGPoint(x: vertex.x + width * horizontal, y: vertex.y + height * vertical)
            }
            outline.addLine(to: point(1, 0))
            if style == .circular {
                outline.addCurve(
                    to: point(0, 1),
                    control1: point(circularCornerControl, 0),
                    control2: point(0, circularCornerControl))
            } else {
                outline.addCurve(
                    to: point(continuousMiddlePointAlong, continuousMiddlePointAcross),
                    control1: point(continuousFirstControl, 0),
                    control2: point(continuousSecondControl, 0))
                outline.addCurve(
                    to: point(continuousMiddlePointAcross, continuousMiddlePointAlong),
                    control1: point(continuousArcControlAlong, continuousArcControlAcross),
                    control2: point(continuousArcControlAcross, continuousArcControlAlong))
                outline.addCurve(
                    to: point(0, 1),
                    control1: point(0, continuousSecondControl),
                    control2: point(0, continuousFirstControl))
            }
        }
        outline.closeSubpath()
        return outline
    }
}
