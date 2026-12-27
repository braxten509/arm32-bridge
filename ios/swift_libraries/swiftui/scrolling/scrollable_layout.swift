// Places items using a program's own scrolling layout.
//
// Used by scroll views with program-defined item positions.
// Uses the scroll area for the viewport and the node tree to keep visible items.
//
// Main parts, in order: layout protocol, item positions, measurement, and placement.

import CoreGraphics

public protocol _ScrollableLayout: Animatable {
    associatedtype StateType = Void
    static func initialState() -> StateType
    func update(state: inout StateType, proxy: inout _ScrollableLayoutProxy)
    associatedtype ItemModifier: ViewModifier = EmptyModifier
    func modifier(for item: _ScrollableLayoutItem, layout: _ScrollLayout, state: StateType) -> ItemModifier
    func decelerationTarget(
        contentOffset: CGPoint, originalContentOffset: CGPoint, velocity: _Velocity<CGSize>, size: CGSize
    ) -> CGPoint?
}

extension _ScrollableLayout where StateType == Void {
    public static func initialState() -> StateType { return () }
}

extension _ScrollableLayout where ItemModifier == EmptyModifier {
    public func modifier(for item: _ScrollableLayoutItem, layout: _ScrollLayout, state: StateType) -> ItemModifier {
        return .identity
    }
}

extension _ScrollableLayout {
    public func decelerationTarget(
        contentOffset: CGPoint, originalContentOffset: CGPoint, velocity: _Velocity<CGSize>, size: CGSize
    ) -> CGPoint? { return nil }

    public subscript<Data: RandomAccessCollection>(data: Data) -> _ScrollView<_ScrollableLayoutView<Data, Self>>
    where Data.Element: View, Data.Index: Hashable {
        return _ScrollView(contentProvider: _ScrollableLayoutView(data: data, layout: self))
    }
}

extension _ScrollableLayout where Self: RandomAccessCollection, Element: View, Index: Hashable {
    public subscript() -> _ScrollView<_ScrollableLayoutView<Self, Self>> { return self[self] }
}

public struct _ScrollLayout: Equatable {
    public var contentOffset: CGPoint
    public var size: CGSize
    public var visibleRect: CGRect

    public init(contentOffset: CGPoint, size: CGSize, visibleRect: CGRect) {
        (self.contentOffset, self.size, self.visibleRect) = (contentOffset, size, visibleRect)
    }
}

public struct _ScrollableLayoutItem: Equatable {
    public var id: AnyHashable
    private let placement: _Placement
    public var proposedSize: CGSize { return placement.proposedSize }
    public var anchor: UnitPoint { return placement.anchor }
    public var anchorPosition: CGPoint { return placement.anchorPosition }

    public init(
        id: AnyHashable, proposedSize: CGSize, anchoring anchor: UnitPoint = .topLeading, at position: CGPoint
    ) {
        self.id = id
        placement = _Placement(proposedSize: proposedSize, anchoring: anchor, at: position)
    }
}

final class ScrollMeasurementCache {
    struct Measurement {
        let proposal: CGSize
        let size: CGSize
    }
    var values: [AnyHashable: Measurement] = [:]
}

public struct _ScrollableLayoutProxy: RandomAccessCollection {
    public let size: CGSize
    public let visibleRect: CGRect
    let identifiers: [AnyHashable]
    let measure: (AnyHashable, CGSize) -> CGSize
    let cache: ScrollMeasurementCache
    public var visibleItems: [_ScrollableLayoutItem] = []
    public var contentSize: CGSize = .zero
    public var validRect: CGRect = .zero

    public var count: Int { return identifiers.count }
    public var startIndex: Int { return identifiers.startIndex }
    public var endIndex: Int { return identifiers.endIndex }
    public subscript(index: Int) -> AnyHashable { return identifiers[index] }

    public mutating func size(of identifier: AnyHashable, in size: CGSize, validatingContent: Bool = true) -> CGSize {
        if !validatingContent, let known = cache.values[identifier], known.proposal == size { return known.size }
        let measured = measure(identifier, size)
        cache.values[identifier] = .init(proposal: size, size: measured)
        return measured
    }

    public mutating func size(at index: Int, in size: CGSize, validatingContent: Bool = true) -> CGSize {
        return self.size(of: self[index], in: size, validatingContent: validatingContent)
    }

    public mutating func removeSize(of identifier: AnyHashable) { cache.values[identifier] = nil }
    public mutating func removeAllSizes() { cache.values.removeAll() }
}

private final class KeptScrollLayout<Layout: _ScrollableLayout> {
    var state = Layout.initialState()
    let cache = ScrollMeasurementCache()
}

nonisolated public struct _ScrollableLayoutView<Data: RandomAccessCollection, Layout: _ScrollableLayout>: View
where Data.Element: View, Data.Index: Hashable {
    let data: Data
    let layout: Layout
    public typealias Body = Never

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let source = view.value
        let node = inputs.node
        let kept = node.kept["layout"] as? KeptScrollLayout<Layout> ?? KeptScrollLayout<Layout>()
        node.kept["layout"] = kept
        let layout = moved(source.layout, inputs, "scroll layout")
        let identifiers = source.data.indices.map { AnyHashable($0) }
        let area = inputs.around.scrolled
        let holder = node.child("scroll items", Self.self)
        holder.environment = inputs.environment
        let inside = inputs.at(holder)
        let measured = node.child("measured scroll items", Self.self)
        measured.environment = inputs.environment
        let measuring = inputs.at(measured)
        var preferences: [_ViewOutputs] = []
        let measure: (AnyHashable, CGSize) -> CGSize = { name, size in
            guard let index = name.base as? Data.Index else { return .zero }
            let outputs = make(source.data[index], name, measuring)
            return layered(outputs.items(), .topLeading).size(ProposedViewSize(size))
        }

        let update: (CGSize, CGRect) -> _ScrollableLayoutProxy = { size, visible in
            var proxy = _ScrollableLayoutProxy(size: size, visibleRect: visible, identifiers: identifiers,
                                               measure: measure, cache: kept.cache)
            measured.remaking {
                node.reading { layout.update(state: &kept.state, proxy: &proxy) }
            }
            return proxy
        }
        area?.scrollLayoutFollowsOffset = true
        let makeItem = { [weak area] in Item(size: { offer in
            let size = area?.containerSize ?? offer.replacingUnspecifiedDimensions()
            let visible = area?.geometry.visibleRect ?? CGRect(origin: .zero, size: size)
            return update(size, visible).contentSize
        }, place: { place, look, host in
            let size = area?.containerSize ?? place.rectangle.size
            let visible = area?.geometry.visibleRect ?? CGRect(origin: .zero, size: size)
            let information = _ScrollLayout(contentOffset: visible.origin, size: size, visibleRect: visible)
            holder.remaking {
                let proxy = update(size, visible)
                preferences = proxy.visibleItems.compactMap { item in
                    guard let index = item.id.base as? Data.Index else { return nil }
                    let modifier = node.reading { layout.modifier(for: item, layout: information, state: kept.state) }
                    let made = make(source.data[index].modifier(modifier), item.id, inside)
                    let contents = layered(made.items(), .topLeading)
                    let offer = ProposedViewSize(item.proposedSize)
                    let measured = contents.size(offer)
                    let rectangle = CGRect(
                        place.rectangle.left + item.anchorPosition.x - item.anchor.x * measured.width,
                        place.rectangle.top + item.anchorPosition.y - item.anchor.y * measured.height,
                        measured.width, measured.height)
                    contents.place(Place(rectangle, offer), look, host)
                    return made
                }
            }
        }) }
        return _ViewOutputs(
            items: { [makeItem()] }, preferences: { key in preferences.flatMap { $0.preferences(key) } }
        )
    }
}

extension _ScrollableLayoutView: _ScrollableContentProvider {
    public typealias Root = _ScrollViewRoot<Self>
    public typealias ScrollableContent = Self
    nonisolated public var scrollableContent: Self { return self }

    nonisolated public func decelerationTarget(
        contentOffset: CGPoint, originalContentOffset: CGPoint, velocity: _Velocity<CGSize>, size: CGSize
    ) -> CGPoint? {
        return layout.decelerationTarget(
            contentOffset: contentOffset, originalContentOffset: originalContentOffset, velocity: velocity, size: size)
    }
}
