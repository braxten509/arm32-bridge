// Says how round each corner of a view is.
//
// Used by views that choose their corners.
// Uses a call of the Objective-C side that rounds the view as it is laid out.
//
// Main parts, in order: one radius, the corners of a view, the view property, and curve names.

import Foundation
import ObjectiveC

public struct UICornerRadius: Equatable, Hashable, ExpressibleByFloatLiteral, ExpressibleByIntegerLiteral,
    CustomStringConvertible
{
    fileprivate enum Kind: Hashable {
        case fixed(Double)
        case concentric(CGFloat?)
    }

    fileprivate let kind: Kind

    private init(_ kind: Kind) { self.kind = kind }

    public static func fixed(_ radius: Double) -> UICornerRadius { UICornerRadius(.fixed(radius)) }

    public static func containerConcentric(minimum: CGFloat? = nil) -> UICornerRadius {
        UICornerRadius(.concentric(minimum))
    }

    public init(floatLiteral value: FloatLiteralType) { kind = .fixed(value) }

    public init(integerLiteral value: IntegerLiteralType) { kind = .fixed(Double(value)) }

    public var description: String {
        switch kind {
        case .fixed(let radius): return "fixed(\(radius))"
        case .concentric(let minimum):
            return minimum.map { "containerConcentric(minimum: \($0))" } ?? "containerConcentric"
        }
    }
}

public struct UICornerConfiguration: Equatable, Hashable, CustomStringConvertible {
    /// Which corners must end up with the same radius.
    private enum Sharing: Hashable {
        case none, all, topAndBottom, leftAndRight, top, bottom, left, right
    }

    /// Top left, top right, bottom left, bottom right; nil leaves a corner square.
    private let radii: [UICornerRadius?]
    private let sharing: Sharing
    private let capsule: Bool
    private let capsuleMaximum: Double?

    private init(_ radii: [UICornerRadius?], _ sharing: Sharing) {
        self.radii = radii
        self.sharing = sharing
        capsule = false
        capsuleMaximum = nil
    }

    private init(capsuleMaximum: Double?) {
        radii = [nil, nil, nil, nil]
        sharing = .all
        capsule = true
        self.capsuleMaximum = capsuleMaximum
    }

    public static func corners(radius: UICornerRadius) -> UICornerConfiguration {
        UICornerConfiguration([radius, radius, radius, radius], .none)
    }

    public static func corners(
        topLeftRadius: UICornerRadius?, topRightRadius: UICornerRadius?,
        bottomLeftRadius: UICornerRadius?, bottomRightRadius: UICornerRadius?
    ) -> UICornerConfiguration {
        UICornerConfiguration([topLeftRadius, topRightRadius, bottomLeftRadius, bottomRightRadius], .none)
    }

    public static func capsule(maximumRadius: Double? = nil) -> UICornerConfiguration {
        UICornerConfiguration(capsuleMaximum: maximumRadius)
    }

    public static func uniformCorners(radius: UICornerRadius) -> UICornerConfiguration {
        UICornerConfiguration([radius, radius, radius, radius], .all)
    }

    public static func uniformEdges(
        topRadius: UICornerRadius, bottomRadius: UICornerRadius
    ) -> UICornerConfiguration {
        UICornerConfiguration([topRadius, topRadius, bottomRadius, bottomRadius], .topAndBottom)
    }

    public static func uniformEdges(
        leftRadius: UICornerRadius, rightRadius: UICornerRadius
    ) -> UICornerConfiguration {
        UICornerConfiguration([leftRadius, rightRadius, leftRadius, rightRadius], .leftAndRight)
    }

    public static func uniformTopRadius(
        _ topRadius: UICornerRadius, bottomLeftRadius: UICornerRadius? = nil,
        bottomRightRadius: UICornerRadius? = nil
    ) -> UICornerConfiguration {
        UICornerConfiguration([topRadius, topRadius, bottomLeftRadius, bottomRightRadius], .top)
    }

    public static func uniformBottomRadius(
        _ bottomRadius: UICornerRadius, topLeftRadius: UICornerRadius? = nil,
        topRightRadius: UICornerRadius? = nil
    ) -> UICornerConfiguration {
        UICornerConfiguration([topLeftRadius, topRightRadius, bottomRadius, bottomRadius], .bottom)
    }

    public static func uniformLeftRadius(
        _ leftRadius: UICornerRadius, topRightRadius: UICornerRadius? = nil,
        bottomRightRadius: UICornerRadius? = nil
    ) -> UICornerConfiguration {
        UICornerConfiguration([leftRadius, topRightRadius, leftRadius, bottomRightRadius], .left)
    }

    public static func uniformRightRadius(
        _ rightRadius: UICornerRadius, topLeftRadius: UICornerRadius? = nil,
        bottomLeftRadius: UICornerRadius? = nil
    ) -> UICornerConfiguration {
        UICornerConfiguration([topLeftRadius, rightRadius, bottomLeftRadius, rightRadius], .right)
    }

    public var description: String {
        if capsule { return capsuleMaximum.map { "capsule(maximumRadius: \($0))" } ?? "capsule" }
        let names = ["topLeft", "topRight", "bottomLeft", "bottomRight"]
        let corners = zip(names, radii).map { "\($0): \($1?.description ?? "none")" }.joined(separator: ", ")
        return sharing == .none ? "corners(\(corners))" : "\(sharing)(\(corners))"
    }

    /// What the Objective-C side draws: a capsule's limit, or a kind and a number for each corner.
    fileprivate var drawingValues: NSDictionary {
        if capsule { return ["capsule": NSNumber(value: capsuleMaximum ?? -1)] }
        let corners: [[NSNumber]] = radii.map { radius in
            switch radius?.kind {
            case .none: return [0, 0]
            case .fixed(let value): return [1, NSNumber(value: value)]
            case .concentric(let minimum): return [2, NSNumber(value: Double(minimum ?? 0))]
            }
        }
        return ["corners": corners, "sharing": String(describing: sharing)]
    }
}

private final class CornerBox {
    let corners: UICornerConfiguration
    init(_ corners: UICornerConfiguration) { self.corners = corners }
}

private var cornerKey: UInt8 = 0

extension UIView {
    @MainActor @preconcurrency public var cornerConfiguration: UICornerConfiguration {
        get {
            let box = objc_getAssociatedObject(self, &cornerKey) as? CornerBox
            return box?.corners ?? .corners(radius: .fixed(0))
        }
        set {
            objc_setAssociatedObject(self, &cornerKey, CornerBox(newValue), .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            let selector = Selector(("_setCornerShape:"))
            if responds(to: selector) { _ = perform(selector, with: newValue.drawingValues) }
        }
    }
}

extension UICornerCurve: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String {
        switch self {
        case .circular: return "circular"
        case .continuous: return "continuous"
        default: return "automatic"
        }
    }

    public var debugDescription: String { "UICornerCurve.\(description)" }
}
