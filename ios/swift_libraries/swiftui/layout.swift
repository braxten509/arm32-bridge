// Gives every part of a screen its size and place, the way SwiftUI does.
//
// A part is offered a size, answers with the one it takes, and is then put somewhere.
//
// Used by `views.swift`, `modifiers.swift` and `platform_views.swift`, which make the items, and by
// `HostingView`, which shows them. Uses UIKit's views as the smallest parts.
//
// Main parts, in order: the values programs use, `Item`, layers and rows of items, frames, and
// `HostingView`.

import CoreGraphics
import UIKit

@frozen
public struct ProposedViewSize: Equatable {
    public var width: CGFloat?
    public var height: CGFloat?

    public static let zero = ProposedViewSize(width: 0, height: 0)
    public static let unspecified = ProposedViewSize(width: nil, height: nil)
    public static let infinity = ProposedViewSize(width: .infinity, height: .infinity)

    @inlinable
    public init(width: CGFloat?, height: CGFloat?) { (self.width, self.height) = (width, height) }

    @inlinable
    public init(_ size: CGSize) { self.init(width: size.width, height: size.height) }

    @inlinable
    public func replacingUnspecifiedDimensions(by size: CGSize = CGSize(width: 10, height: 10)) -> CGSize {
        return CGSize(width: width ?? size.width, height: height ?? size.height)
    }
}

@frozen
public struct EdgeInsets: Equatable {
    public var top: CGFloat
    public var leading: CGFloat
    public var bottom: CGFloat
    public var trailing: CGFloat

    @inlinable
    public init(top: CGFloat, leading: CGFloat, bottom: CGFloat, trailing: CGFloat) {
        (self.top, self.leading, self.bottom, self.trailing) = (top, leading, bottom, trailing)
    }

    @inlinable
    public init() { self.init(top: 0, leading: 0, bottom: 0, trailing: 0) }
}

@frozen
public enum Edge: Int8, CaseIterable {
    case top, leading, bottom, trailing

    @frozen
    public struct Set: OptionSet {
        public let rawValue: Int8
        public init(rawValue: Int8) { self.rawValue = rawValue }
        public init(_ edge: Edge) { self.init(rawValue: 1 << edge.rawValue) }

        public static let top = Set(.top)
        public static let leading = Set(.leading)
        public static let bottom = Set(.bottom)
        public static let trailing = Set(.trailing)
        public static let all: Set = [.top, .leading, .bottom, .trailing]
        public static let horizontal: Set = [.leading, .trailing]
        public static let vertical: Set = [.top, .bottom]
    }
}

@frozen
public struct SafeAreaRegions: OptionSet {
    public let rawValue: UInt
    @inlinable
    public init(rawValue: UInt) { self.rawValue = rawValue }

    public static let container = SafeAreaRegions(rawValue: 1)
    public static let keyboard = SafeAreaRegions(rawValue: 2)
    public static let all = SafeAreaRegions(rawValue: .max)
}

/// Which line of a part meets the same line of what it stands in: 0 is its start, 1 its end.
@frozen
public struct AlignmentKey: Hashable {
    private let bits: UInt

    init(share: CGFloat) { bits = UInt(share * 2) }

    var share: CGFloat { return CGFloat(bits) / 2 }
}

@frozen
public struct HorizontalAlignment: Equatable {
    public let key: AlignmentKey

    init(share: CGFloat) { key = AlignmentKey(share: share) }

    public static let leading = HorizontalAlignment(share: 0)
    public static let center = HorizontalAlignment(share: 0.5)
    public static let trailing = HorizontalAlignment(share: 1)
}

@frozen
public struct VerticalAlignment: Equatable {
    public let key: AlignmentKey

    init(share: CGFloat) { key = AlignmentKey(share: share) }

    public static let top = VerticalAlignment(share: 0)
    public static let center = VerticalAlignment(share: 0.5)
    public static let bottom = VerticalAlignment(share: 1)
    public static let firstTextBaseline = VerticalAlignment(share: 0.5)
    public static let lastTextBaseline = VerticalAlignment(share: 0.5)
}

@frozen
public struct Alignment: Equatable {
    public var horizontal: HorizontalAlignment
    public var vertical: VerticalAlignment

    @inlinable
    public init(horizontal: HorizontalAlignment, vertical: VerticalAlignment) {
        self.horizontal = horizontal
        self.vertical = vertical
    }

    public static let center = Alignment(horizontal: .center, vertical: .center)
    public static let leading = Alignment(horizontal: .leading, vertical: .center)
    public static let trailing = Alignment(horizontal: .trailing, vertical: .center)
    public static let top = Alignment(horizontal: .center, vertical: .top)
    public static let bottom = Alignment(horizontal: .center, vertical: .bottom)
    public static let topLeading = Alignment(horizontal: .leading, vertical: .top)
    public static let topTrailing = Alignment(horizontal: .trailing, vertical: .top)
    public static let bottomLeading = Alignment(horizontal: .leading, vertical: .bottom)
    public static let bottomTrailing = Alignment(horizontal: .trailing, vertical: .bottom)

    /// Where something of `size` goes inside `whole`.
    func rectangle(_ size: CGSize, in whole: CGRect) -> CGRect {
        return CGRect(
            x: whole.origin.x + (whole.size.width - size.width) * horizontal.key.share,
            y: whole.origin.y + (whole.size.height - size.height) * vertical.key.share,
            width: size.width, height: size.height)
    }
}

/// How the parts now being placed are to look.
struct Look {
    var opacity: CGFloat = 1
    var isTouchable = true
}

/// One part of the screen, as big as it wants to be for the room it is offered.
struct Item {
    var size: (ProposedViewSize) -> CGSize
    var place: (CGRect, Look, HostingView) -> Void
    /// Drawn above parts with a lower number.
    var height: Double = 0
    /// An empty part that takes what is left, only along the row it stands in.
    var isSpacer = false

    /// A part that takes all it is offered, or `least` when it may choose.
    static func filling(_ view: UIView, least: CGFloat = 10) -> Item {
        return Item(
            size: { $0.replacingUnspecifiedDimensions(by: CGSize(width: least, height: least)) },
            place: { rectangle, look, host in host.show(view, rectangle, look) })
    }

    /// The same part, offered and given other sizes and places.
    func changed(
        size: @escaping (ProposedViewSize, Item) -> CGSize, place: @escaping (CGRect, Item) -> CGRect
    ) -> Item {
        var changed = self
        changed.size = { size($0, self) }
        changed.place = { rectangle, look, host in self.place(place(rectangle, self), look, host) }
        return changed
    }

    func looking(_ change: @escaping (inout Look) -> Void) -> Item {
        var changed = self
        changed.place = { rectangle, look, host in
            var look = look
            change(&look)
            self.place(rectangle, look, host)
        }
        return changed
    }
}

/// Parts on top of each other.
func layered(_ items: [Item], _ alignment: Alignment) -> Item {
    return Item(
        size: { offer in
            items.map { $0.size(offer) }.reduce(.zero) {
                CGSize(width: max($0.width, $1.width), height: max($0.height, $1.height))
            }
        },
        place: { rectangle, look, host in
            // `sorted` may swap equal ones; their order decides then.
            let order = items.indices.sorted { (items[$0].height, $0) < (items[$1].height, $1) }
            for item in order.map({ items[$0] }) {
                let size = item.size(ProposedViewSize(rectangle.size))
                item.place(alignment.rectangle(size, in: rectangle), look, host)
            }
        })
}

/// A frame that says how wide and high it is.
func framed(_ item: Item, width: CGFloat?, height: CGFloat?, _ alignment: Alignment) -> Item {
    func offer(_ offered: ProposedViewSize) -> ProposedViewSize {
        return ProposedViewSize(width: width ?? offered.width, height: height ?? offered.height)
    }
    return item.changed(
        size: { offered, item in
            if let width, let height { return CGSize(width: width, height: height) }
            let own = item.size(offer(offered))
            return CGSize(width: width ?? own.width, height: height ?? own.height)
        },
        place: { rectangle, item in
            alignment.rectangle(item.size(offer(ProposedViewSize(rectangle.size))), in: rectangle)
        })
}

/// The smallest and largest a frame may be along one side.
struct Limits {
    var least: CGFloat?
    var ideal: CGFloat?
    var most: CGFloat?

    func clamped(_ value: CGFloat) -> CGFloat { return max(min(value, most ?? .infinity), least ?? 0) }

    func offer(_ offered: CGFloat?) -> CGFloat? {
        guard let offered = offered ?? ideal else { return nil }
        return clamped(offered)
    }

    /// The frame's own length: the room offered within its limits, or the part's own.
    func length(_ offered: CGFloat?, _ own: CGFloat) -> CGFloat {
        guard let offered = offered ?? ideal else { return clamped(own) }
        let low = least ?? min(own, most ?? own)
        let high = most ?? max(own, least ?? own)
        return max(low, min(high, offered))
    }
}

func framed(_ item: Item, _ width: Limits, _ height: Limits, _ alignment: Alignment) -> Item {
    func offer(_ offered: ProposedViewSize) -> ProposedViewSize {
        return ProposedViewSize(width: width.offer(offered.width), height: height.offer(offered.height))
    }
    return item.changed(
        size: { offered, item in
            let own = item.size(offer(offered))
            return CGSize(
                width: width.length(offered.width, own.width), height: height.length(offered.height, own.height))
        },
        place: { rectangle, item in
            alignment.rectangle(item.size(offer(ProposedViewSize(rectangle.size))), in: rectangle)
        })
}

/// The one UIKit view that holds a screen's parts.
final class HostingView: UIView {
    let updates = Updates()
    /// The parts to show, asked anew for each layout.
    var items: () -> [Item] = { [] }
    weak var controller: UIViewController?
    private var laidOutSize: CGSize?
    private var shown: [UIView] = []
    private var isArranging = false

    override init(frame: CGRect) {
        super.init(frame: frame)
        updates.host = self
        updates.arrange = { [weak self] in self?.arrange() }
    }

    required init?(coder: NSCoder) { fatalError("a hosting view is never read from a file") }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard laidOutSize != bounds.size else { return }
        arrange()
    }

    func arrange() {
        guard !isArranging else { return }
        isArranging = true
        defer { isArranging = false }
        laidOutSize = bounds.size
        let before = shown
        shown = []
        layered(items(), .center).place(bounds, Look(), self)
        let now = Set(shown.map { ObjectIdentifier($0) })
        for view in before where !now.contains(ObjectIdentifier(view)) && view.superview === self {
            view.removeFromSuperview()
        }
        for (index, view) in shown.enumerated() where subviews.count <= index || subviews[index] !== view {
            insertSubview(view, at: index)
        }
    }

    func show(_ view: UIView, _ rectangle: CGRect, _ look: Look) {
        // Setting a frame anew would lay the view out again, and undo a turn it was given.
        if view.frame != rectangle { view.frame = rectangle }
        if view.alpha != look.opacity { view.alpha = look.opacity }
        if !look.isTouchable { view.isUserInteractionEnabled = false }
        shown.append(view)
    }
}
