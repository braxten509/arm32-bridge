// Describes the outlines UIKit uses for pointer and hover effects.
//
// Used by views and interactions that draw an outline around content.
// Uses Core Graphics bounds and UIKit paths.
//
// Main parts, in order: shape storage, resolution, and descriptions.

import Foundation
import CoreGraphics

public protocol UIShapeProvider: Equatable {
    typealias Context = UIShape.ResolutionContext
    typealias Resolved = UIShape.Resolved

    func resolve(in context: Context) -> Resolved
}

public struct UIShape: UIShapeProvider {
    private indirect enum Kind {
        case rectangle(CGRect?, CGFloat, UICornerCurve, UIRectCorner)
        case capsule
        case circle
        case path(UIBezierPath)
        case inset(UIShape, UIEdgeInsets)
        case provider(any UIShapeProvider)
    }

    private let kind: Kind

    private init(_ kind: Kind) { self.kind = kind }

    public init(_ provider: some UIShapeProvider) {
        self = (provider as? UIShape) ?? UIShape(.provider(provider))
    }

    public static var rect: Self { .rect(cornerRadius: 0) }
    public static var capsule: Self { Self(.capsule) }
    public static var circle: Self { Self(.circle) }

    public static func rect(
        cornerRadius: CGFloat, cornerCurve: UICornerCurve = .automatic, maskedCorners: UIRectCorner = .allCorners
    ) -> Self {
        Self(.rectangle(nil, cornerRadius, cornerCurve, maskedCorners))
    }

    public static func fixedRect(
        _ rect: CGRect, cornerRadius: CGFloat = 0,
        cornerCurve: UICornerCurve = .automatic, maskedCorners: UIRectCorner = .allCorners
    ) -> Self {
        Self(.rectangle(rect, cornerRadius, cornerCurve, maskedCorners))
    }

    public static func path(_ path: UIBezierPath) -> Self {
        Self(.path(path.copy() as! UIBezierPath))
    }

    public func inset(by insets: UIEdgeInsets) -> Self {
        insets == .zero ? self : Self(.inset(self, insets))
    }

    public func inset(by amount: CGFloat) -> Self {
        inset(by: UIEdgeInsets(top: amount, left: amount, bottom: amount, right: amount))
    }

    public struct ResolutionContext {
        public var contentShape: Resolved
    }

    public struct Resolved: Equatable {
        public let shape: UIShape
        private let outline: CGPath
        public var boundingRect: CGRect { outline.boundingBoxOfPath }
        public var path: UIBezierPath { UIBezierPath(cgPath: outline) }

        fileprivate init(shape: UIShape, outline: CGPath) {
            self.shape = shape
            self.outline = outline
        }

        public func inset(by insets: UIEdgeInsets) -> Self {
            shape.inset(by: insets).resolve(in: ResolutionContext(contentShape: self))
        }

        public func inset(by amount: CGFloat) -> Self {
            inset(by: UIEdgeInsets(top: amount, left: amount, bottom: amount, right: amount))
        }

        public static func == (lhs: Self, rhs: Self) -> Bool {
            lhs.shape == rhs.shape && lhs.outline == rhs.outline
        }
    }

    public func resolve(in context: ResolutionContext) -> Resolved {
        let bounds = context.contentShape.boundingRect
        let outline: UIBezierPath
        switch kind {
        case .rectangle(let fixed, let radius, _, let corners):
            let frame = fixed ?? bounds
            let radius = max(0, min(radius, min(frame.width, frame.height) / 2))
            let radii = CGSize(width: radius, height: radius)
            outline = UIBezierPath(roundedRect: frame, byRoundingCorners: corners, cornerRadii: radii)
        case .capsule:
            outline = UIBezierPath(roundedRect: bounds, cornerRadius: min(bounds.width, bounds.height) / 2)
        case .circle:
            let side = min(bounds.width, bounds.height)
            outline = UIBezierPath(ovalIn: CGRect(
                x: bounds.midX - side / 2, y: bounds.midY - side / 2, width: side, height: side
            ))
        case .path(let path):
            outline = path
        case .inset(let original, let insets):
            let resolved = original.resolve(in: context)
            let frame = resolved.boundingRect
            let smaller = CGRect(
                x: frame.minX + insets.left, y: frame.minY + insets.top,
                width: max(0, frame.width - insets.left - insets.right),
                height: max(0, frame.height - insets.top - insets.bottom)
            )
            let scaleX = frame.width > 0 ? smaller.width / frame.width : 1
            let scaleY = frame.height > 0 ? smaller.height / frame.height : 1
            outline = resolved.path
            outline.apply(CGAffineTransform(
                a: scaleX, b: 0, c: 0, d: scaleY,
                tx: smaller.minX - frame.minX * scaleX, ty: smaller.minY - frame.minY * scaleY
            ))
        case .provider(let provider):
            return provider.resolve(in: context)
        }
        return Resolved(shape: self, outline: outline.cgPath)
    }

    private static func equal<Provider: UIShapeProvider>(
        _ first: Provider, _ second: any UIShapeProvider
    ) -> Bool {
        (second as? Provider) == first
    }

    public static func == (lhs: Self, rhs: Self) -> Bool {
        switch (lhs.kind, rhs.kind) {
        case (.rectangle(let leftRect, let leftRadius, let leftCurve, let leftCorners),
              .rectangle(let rightRect, let rightRadius, let rightCurve, let rightCorners)):
            return leftRect == rightRect && leftRadius == rightRadius
                && leftCurve == rightCurve && leftCorners == rightCorners
        case (.capsule, .capsule), (.circle, .circle): return true
        case (.path(let left), .path(let right)): return left.cgPath == right.cgPath
        case (.inset(let left, let leftInsets), .inset(let right, let rightInsets)):
            return leftInsets == rightInsets && left == right
        case (.provider(let left), .provider(let right)):
            return equal(left, right)
        default: return false
        }
    }
}

extension UIShape: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        switch kind {
        case .rectangle(let frame, let radius, let curve, let corners):
            let settings = "\(radius), \(curve), \(corners.rawValue)"
            return frame.map { "fixedRect(\($0), \(settings))" } ?? "rect(\(settings))"
        case .capsule: return "capsule"
        case .circle: return "circle"
        case .path(let path): return "path(\(path))"
        case .inset(let shape, let insets): return "\(shape).inset(by: \(insets))"
        case .provider(let provider): return String(describing: provider)
        }
    }

    public var debugDescription: String { "UIShape.\(description)" }
}

extension UIShape.Resolved: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { "\(shape) in \(boundingRect)" }
    public var debugDescription: String { "UIShape.Resolved(\(description))" }
}

