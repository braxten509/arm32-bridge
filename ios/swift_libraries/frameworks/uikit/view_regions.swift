// Parts of a view's area: regions that are covered or split, and the areas content should keep to.
//
// Used by layout code that avoids cameras, folds, bars, and margins.
// Uses the view's own safe area, margins, and layout guides.
//
// Main parts, in order: reserved regions, layout regions, and the frame of a popover's source.

import Foundation
import CoreGraphics
import ObjectiveC

extension UIView {
    public struct ReservedRegion: Equatable, Hashable, Identifiable {
        public let id: UIView.ReservedRegion.ID
        public let kind: UIView.ReservedRegion.Kind
        public let frame: CGRect
        public let margins: UIEdgeInsets
        public let isActive: Bool

        public func hash(into hasher: inout Hasher) {
            hasher.combine(id)
            hasher.combine(kind)
            hasher.combine(frame.origin.x)
            hasher.combine(frame.origin.y)
            hasher.combine(frame.width)
            hasher.combine(frame.height)
            hasher.combine(isActive)
        }

        public static func == (a: UIView.ReservedRegion, b: UIView.ReservedRegion) -> Bool {
            a.id == b.id && a.kind == b.kind && a.frame == b.frame && a.margins == b.margins
                && a.isActive == b.isActive
        }
    }

    /// The covered or split parts of the screen that touch this view.
    @MainActor @preconcurrency public func reservedRegions(
        kind: UIView.ReservedRegion.Kind, options: UIView.ReservedRegion.QueryOptions = []
    ) -> [UIView.ReservedRegion] {
        // No screen that Game Bridge describes has a fold, or tells where its camera sits.
        []
    }
}

extension UIView.ReservedRegion {
    public struct ID: Equatable, Hashable {
        let number: Int
    }

    public struct Kind: Equatable, Hashable {
        let name: String

        public static let occlusion = UIView.ReservedRegion.Kind(name: "occlusion")
        public static let division = UIView.ReservedRegion.Kind(name: "division")
    }

    public struct QueryOptions: OptionSet {
        public static let includeInactive = UIView.ReservedRegion.QueryOptions(rawValue: 1)

        public init(rawValue: UInt) { self.rawValue = rawValue }

        public let rawValue: UInt
    }
}

extension UIView.ReservedRegion.ID: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { "\(number)" }
    public var debugDescription: String { "ReservedRegion.ID(\(number))" }
    public var customMirror: Mirror { Mirror(self, children: ["number": number], displayStyle: .struct) }
}

extension UIView.ReservedRegion.Kind: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { name }
    public var debugDescription: String { "ReservedRegion.Kind.\(name)" }
    public var customMirror: Mirror { Mirror(self, children: ["name": name], displayStyle: .struct) }
}

private final class RegionGuides {
    var guides: [UIView.LayoutRegion: UILayoutGuide] = [:]
}

private var guidesKey: UInt8 = 0

extension UIView {
    public struct LayoutRegion: Hashable, Equatable {
        public enum AdaptivityAxis: Equatable {
            case horizontal
            case vertical
        }

        enum Area: Hashable {
            case safeArea
            case margins
            case readableContent
            case bar(edge: UInt, isDirectional: Bool, extent: CGFloat?)
        }

        let area: Area
        let adaptation: AdaptivityAxis?

        public static func safeArea(cornerAdaptation: UIView.LayoutRegion.AdaptivityAxis? = nil) -> LayoutRegion {
            LayoutRegion(area: .safeArea, adaptation: cornerAdaptation)
        }

        public static func margins(cornerAdaptation: UIView.LayoutRegion.AdaptivityAxis? = nil) -> LayoutRegion {
            LayoutRegion(area: .margins, adaptation: cornerAdaptation)
        }

        public static func readableContent(
            cornerAdaptation: UIView.LayoutRegion.AdaptivityAxis? = nil
        ) -> LayoutRegion {
            LayoutRegion(area: .readableContent, adaptation: cornerAdaptation)
        }

        public static func bar(onEdge edge: UIRectEdge, extent: CGFloat) -> LayoutRegion {
            LayoutRegion(area: .bar(edge: edge.rawValue, isDirectional: false, extent: extent), adaptation: nil)
        }

        public static func bar(onEdge edge: NSDirectionalRectEdge, extent: CGFloat) -> LayoutRegion {
            LayoutRegion(area: .bar(edge: edge.rawValue, isDirectional: true, extent: extent), adaptation: nil)
        }

        public static func bar(onEdge edge: UIRectEdge) -> LayoutRegion {
            LayoutRegion(area: .bar(edge: edge.rawValue, isDirectional: false, extent: nil), adaptation: nil)
        }

        public static func bar(onEdge edge: NSDirectionalRectEdge) -> LayoutRegion {
            LayoutRegion(area: .bar(edge: edge.rawValue, isDirectional: true, extent: nil), adaptation: nil)
        }
    }

    /// A bar's strip is as tall as a toolbar when no size is given.
    private func barStrip(edge: UInt, isDirectional: Bool, extent: CGFloat?) -> (UIRectEdge, CGFloat) {
        var side = UIRectEdge(rawValue: edge)
        if isDirectional {
            let asked = NSDirectionalRectEdge(rawValue: edge)
            let isRightToLeft = effectiveUserInterfaceLayoutDirection == .rightToLeft
            if asked == .leading {
                side = isRightToLeft ? .right : .left
            } else if asked == .trailing {
                side = isRightToLeft ? .left : .right
            } else {
                side = asked == .top ? .top : .bottom
            }
        }
        return (side, extent ?? 44)
    }

    @MainActor @preconcurrency public func edgeInsets(for region: UIView.LayoutRegion) -> UIEdgeInsets {
        switch region.area {
        case .safeArea: return safeAreaInsets
        case .margins: return layoutMargins
        case .readableContent:
            let frame = readableContentGuide.layoutFrame
            return UIEdgeInsets(
                top: frame.minY - bounds.minY, left: frame.minX - bounds.minX,
                bottom: bounds.maxY - frame.maxY, right: bounds.maxX - frame.maxX)
        case .bar(let edge, let isDirectional, let extent):
            let (side, size) = barStrip(edge: edge, isDirectional: isDirectional, extent: extent)
            var insets = safeAreaInsets
            if side == .top { insets.top += size }
            if side == .bottom { insets.bottom += size }
            if side == .left { insets.left += size }
            if side == .right { insets.right += size }
            return insets
        }
    }

    @MainActor @preconcurrency public func directionalEdgeInsets(
        for region: UIView.LayoutRegion
    ) -> NSDirectionalEdgeInsets {
        let insets = edgeInsets(for: region)
        let isRightToLeft = effectiveUserInterfaceLayoutDirection == .rightToLeft
        return NSDirectionalEdgeInsets(
            top: insets.top, leading: isRightToLeft ? insets.right : insets.left,
            bottom: insets.bottom, trailing: isRightToLeft ? insets.left : insets.right)
    }

    @MainActor @preconcurrency public func layoutGuide(for region: UIView.LayoutRegion) -> UILayoutGuide {
        switch region.area {
        case .safeArea: return safeAreaLayoutGuide
        case .margins: return layoutMarginsGuide
        case .readableContent: return readableContentGuide
        case .bar(let edge, let isDirectional, let extent):
            let kept = objc_getAssociatedObject(self, &guidesKey) as? RegionGuides ?? RegionGuides()
            objc_setAssociatedObject(self, &guidesKey, kept, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            if let guide = kept.guides[region] { return guide }
            let (side, size) = barStrip(edge: edge, isDirectional: isDirectional, extent: extent)
            let guide = UILayoutGuide()
            addLayoutGuide(guide)
            let area = safeAreaLayoutGuide
            var constraints: [NSLayoutConstraint] = []
            if side == .top || side == .bottom {
                constraints = [
                    guide.leftAnchor.constraint(equalTo: leftAnchor),
                    guide.rightAnchor.constraint(equalTo: rightAnchor),
                    side == .top
                        ? guide.topAnchor.constraint(equalTo: topAnchor)
                        : guide.bottomAnchor.constraint(equalTo: bottomAnchor),
                    side == .top
                        ? guide.bottomAnchor.constraint(equalTo: area.topAnchor, constant: size)
                        : guide.topAnchor.constraint(equalTo: area.bottomAnchor, constant: -size)
                ]
            } else {
                constraints = [
                    guide.topAnchor.constraint(equalTo: topAnchor),
                    guide.bottomAnchor.constraint(equalTo: bottomAnchor),
                    side == .left
                        ? guide.leftAnchor.constraint(equalTo: leftAnchor)
                        : guide.rightAnchor.constraint(equalTo: rightAnchor),
                    side == .left
                        ? guide.rightAnchor.constraint(equalTo: area.leftAnchor, constant: size)
                        : guide.leftAnchor.constraint(equalTo: area.rightAnchor, constant: -size)
                ]
            }
            NSLayoutConstraint.activate(constraints)
            kept.guides[region] = guide
            return guide
        }
    }
}

extension UIPopoverPresentationControllerSourceItem {
    public func frame(in referenceView: UIView) -> CGRect? {
        MainActor.assumeIsolated {
            let source = (self as? UIView) ?? (self as? UIBarButtonItem)?.customView
            guard let source, source.window != nil, source.window === referenceView.window else { return nil }
            return source.convert(source.bounds, to: referenceView)
        }
    }
}
