// Rows, columns and layers of views, and the room between them.
//
// Used by programs' views. Uses `Layout` to run them, and `ViewSpacing` for gaps nobody named.
//
// Main parts, in order: how a stack shares its room, `HStack` and `VStack` with their layouts,
// `ZStack`, and `Spacer`.

import CoreGraphics

/// What a stack finds out once about the views in it.
public struct _StackLayoutCache {
    /// The gap before each view but the first.
    fileprivate var gaps: [CGFloat] = []
}

/// Shares room along one side among views, as `HStack` and `VStack` do.
private struct Sharing {
    let axis: Axis
    let spacing: CGFloat?
    /// The line that the views share, across the way they run.
    let line: AlignmentKey

    func gaps(_ views: LayoutSubviews) -> [CGFloat] {
        return zip(views, views.dropFirst()).map { spacing ?? $0.spacing.distance(to: $1.spacing, along: axis) }
    }

    private func along(_ size: CGSize) -> CGFloat { return axis == .horizontal ? size.width : size.height }

    private func offer(_ along: CGFloat?, _ across: CGFloat?) -> ProposedViewSize {
        return axis == .horizontal
            ? ProposedViewSize(width: along, height: across) : ProposedViewSize(width: across, height: along)
    }

    /// The offer that each view is to take, once each has its share.
    private func shares(_ offered: ProposedViewSize, _ views: LayoutSubviews, _ gaps: [CGFloat]) -> [ProposedViewSize] {
        let across = axis == .horizontal ? offered.height : offered.width
        guard let whole = axis == .horizontal ? offered.width : offered.height, views.count > 1 || !gaps.isEmpty else {
            return views.map { _ in offered }
        }
        if whole == .infinity { return views.map { _ in offer(.infinity, across) } }
        func least(_ view: LayoutSubview) -> CGFloat { return along(view.sizeThatFits(offer(0, across))) }
        func most(_ view: LayoutSubview) -> CGFloat { return along(view.sizeThatFits(offer(.infinity, across))) }
        var shares = views.map { _ in offer(0, across) }
        var rest = whole - gaps.reduce(0, +)
        let levels = Set(views.map { $0.priority }).sorted(by: >)
        // What the less important ones need at the very least is set aside first.
        var asideByLevel: [Double: CGFloat] = [:]
        if levels.count > 1 { for view in views { asideByLevel[view.priority, default: 0] += least(view) } }
        for (number, level) in levels.enumerated() {
            let aside = levels.dropFirst(number + 1).reduce(0) { $0 + (asideByLevel[$1] ?? 0) }
            var room = rest - aside
            // The least flexible take their part first; what they leave is for the others.
            let equals = views.indices.filter { views[$0].priority == level }
            // Of those without an end, the ones that need most at the very least.
            let flexible = equals.map { index -> (index: Int, by: CGFloat, least: CGFloat) in
                guard equals.count > 1 else { return (index, 0, 0) }
                let least = least(views[index])
                return (index, most(views[index]) - least, least)
            }
            func need(_ entry: (index: Int, by: CGFloat, least: CGFloat)) -> CGFloat {
                return entry.by == .infinity ? -entry.least : 0
            }
            let order = flexible.sorted { ($0.by, need($0), $0.index) < ($1.by, need($1), $1.index) }
            for (place, entry) in order.enumerated() {
                let share = max(room, 0) / CGFloat(order.count - place)
                shares[entry.index] = offer(share, across)
                let taken = along(views[entry.index].sizeThatFits(shares[entry.index]))
                room -= taken
                rest -= taken
            }
        }
        return shares
    }

    /// The places of all views from the start of a stack's room, and the size of the whole.
    func places(
        _ offered: ProposedViewSize, _ views: LayoutSubviews, _ gaps: [CGFloat]
    ) -> (places: [(corner: CGPoint, offer: ProposedViewSize)], size: CGSize) {
        let shares = shares(offered, views, gaps)
        let all = zip(views, shares).map { $0.dimensions(in: $1) }
        func before(_ view: ViewDimensions) -> CGFloat {
            return axis == .horizontal
                ? view[VerticalAlignment(key: line)] : view[HorizontalAlignment(key: line)]
        }
        let start = all.map(before).max() ?? 0
        var (end, passed): (CGFloat, CGFloat) = (0, 0)
        var places: [(corner: CGPoint, offer: ProposedViewSize)] = []
        for (index, view) in all.enumerated() {
            if index > 0 { passed += gaps[index - 1] }
            let aside = start - before(view)
            let corner = axis == .horizontal ? CGPoint(x: passed, y: aside) : CGPoint(x: aside, y: passed)
            places.append((corner, shares[index]))
            passed += along(view.size)
            end = max(end, aside + (axis == .horizontal ? view.height : view.width))
        }
        return (places, axis == .horizontal ? CGSize(width: passed, height: end) : CGSize(width: end, height: passed))
    }

    func place(_ bounds: CGRect, _ offered: ProposedViewSize, _ views: LayoutSubviews, _ gaps: [CGFloat]) {
        for (view, place) in zip(views, places(offered, views, gaps).places) {
            let position = CGPoint(x: bounds.origin.x + place.corner.x, y: bounds.origin.y + place.corner.y)
            view.place(at: position, proposal: place.offer)
        }
    }
}

/// A row or a column: only what it shares its room by differs.
private protocol StackLayout: Stacking where Cache == _StackLayoutCache {
    var sharing: Sharing { get }
}

extension StackLayout {
    fileprivate func madeCache(_ subviews: LayoutSubviews) -> _StackLayoutCache {
        return _StackLayoutCache(gaps: sharing.gaps(subviews))
    }
    fileprivate func fittingSize(
        _ proposal: ProposedViewSize, _ subviews: LayoutSubviews, _ cache: _StackLayoutCache
    ) -> CGSize { return sharing.places(proposal, subviews, cache.gaps).size }

    /// The gap at a side of the whole is that of the views that lie there.
    fileprivate func ownSpacing(_ subviews: LayoutSubviews) -> ViewSpacing {
        guard var whole = subviews.first?.spacing, let last = subviews.last?.spacing else { return ViewSpacing() }
        let isRow = sharing.axis == .horizontal
        for view in subviews.dropFirst() { whole.formUnion(view.spacing, edges: isRow ? .vertical : .horizontal) }
        whole.take(last, isRow ? .trailing : .bottom)
        return whole
    }
}

@frozen
public struct _HStackLayout {
    public var alignment: VerticalAlignment
    public var spacing: CGFloat?
    @inlinable
    public init(alignment: VerticalAlignment = .center, spacing: CGFloat? = nil) {
        self.alignment = alignment
        self.spacing = spacing
    }
}

extension _HStackLayout: _VariadicView.UnaryViewRoot {
    public typealias Body = Never
    nonisolated public static func _makeView(
        root: _GraphValue<_HStackLayout>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs { return _makeLayoutView(root: root, inputs: inputs, body: body) }
}

extension _HStackLayout: StackLayout {
    public typealias Cache = _StackLayoutCache
    public typealias AnimatableData = EmptyAnimatableData
    public static var layoutProperties: LayoutProperties {
        var properties = LayoutProperties()
        properties.stackOrientation = .horizontal
        return properties
    }
    fileprivate var sharing: Sharing { return Sharing(axis: .horizontal, spacing: spacing, line: alignment.key) }
    public func makeCache(subviews: Subviews) -> Cache { return madeCache(subviews) }
    public func spacing(subviews: Subviews, cache: inout Cache) -> ViewSpacing { return ownSpacing(subviews) }
    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize {
        return fittingSize(proposal, subviews, cache)
    }
    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) {
        sharing.place(bounds, proposal, subviews, cache.gaps)
    }
}

@frozen
public struct _VStackLayout {
    public var alignment: HorizontalAlignment
    public var spacing: CGFloat?
    @inlinable
    public init(alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil) {
        self.alignment = alignment
        self.spacing = spacing
    }
}

extension _VStackLayout: _VariadicView.UnaryViewRoot {
    public typealias Body = Never
    nonisolated public static func _makeView(
        root: _GraphValue<_VStackLayout>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs { return _makeLayoutView(root: root, inputs: inputs, body: body) }
}

extension _VStackLayout: StackLayout {
    public typealias Cache = _StackLayoutCache
    public typealias AnimatableData = EmptyAnimatableData
    public static var layoutProperties: LayoutProperties {
        var properties = LayoutProperties()
        properties.stackOrientation = .vertical
        return properties
    }
    fileprivate var sharing: Sharing { return Sharing(axis: .vertical, spacing: spacing, line: alignment.key) }
    public func makeCache(subviews: Subviews) -> Cache { return madeCache(subviews) }
    public func spacing(subviews: Subviews, cache: inout Cache) -> ViewSpacing { return ownSpacing(subviews) }
    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize {
        return fittingSize(proposal, subviews, cache)
    }
    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) {
        sharing.place(bounds, proposal, subviews, cache.gaps)
    }
}

@frozen
nonisolated public struct HStack<Content: View>: View {
    @usableFromInline
    internal var _tree: _VariadicView.Tree<_HStackLayout, Content>
    public typealias Body = Never
    @inlinable
    nonisolated public init(
        alignment: VerticalAlignment = .center, spacing: CGFloat? = nil, @ViewBuilder content: () -> Content
    ) { _tree = .init(_HStackLayout(alignment: alignment, spacing: spacing)) { content() } }

    public static func _makeView(view: _GraphValue<HStack<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        return _VariadicView.Tree._makeView(view: _GraphValue(view.value._tree), inputs: inputs)
    }
}

@frozen
nonisolated public struct VStack<Content: View>: View {
    @usableFromInline
    internal var _tree: _VariadicView.Tree<_VStackLayout, Content>
    public typealias Body = Never
    @inlinable
    nonisolated public init(
        alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil, @ViewBuilder content: () -> Content
    ) { _tree = .init(_VStackLayout(alignment: alignment, spacing: spacing)) { content() } }

    public static func _makeView(view: _GraphValue<VStack<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        return _VariadicView.Tree._makeView(view: _GraphValue(view.value._tree), inputs: inputs)
    }
}

@frozen
public struct HStackLayout: StackLayout {
    public var alignment: VerticalAlignment
    public var spacing: CGFloat?
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Cache = _HStackLayout.Cache
    @inlinable
    public init(alignment: VerticalAlignment = .center, spacing: CGFloat? = nil) {
        self.alignment = alignment
        self.spacing = spacing
    }
    public static var layoutProperties: LayoutProperties { return _HStackLayout.layoutProperties }
    fileprivate var sharing: Sharing { return Sharing(axis: .horizontal, spacing: spacing, line: alignment.key) }
    public func makeCache(subviews: Subviews) -> Cache { return madeCache(subviews) }
    public func spacing(subviews: Subviews, cache: inout Cache) -> ViewSpacing { return ownSpacing(subviews) }
    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize {
        return fittingSize(proposal, subviews, cache)
    }
    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) {
        sharing.place(bounds, proposal, subviews, cache.gaps)
    }
}

@frozen
public struct VStackLayout: StackLayout {
    public var alignment: HorizontalAlignment
    public var spacing: CGFloat?
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Cache = _VStackLayout.Cache
    @inlinable
    public init(alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil) {
        self.alignment = alignment
        self.spacing = spacing
    }
    public static var layoutProperties: LayoutProperties { return _VStackLayout.layoutProperties }
    fileprivate var sharing: Sharing { return Sharing(axis: .vertical, spacing: spacing, line: alignment.key) }
    public func makeCache(subviews: Subviews) -> Cache { return madeCache(subviews) }
    public func spacing(subviews: Subviews, cache: inout Cache) -> ViewSpacing { return ownSpacing(subviews) }
    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize {
        return fittingSize(proposal, subviews, cache)
    }
    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) {
        sharing.place(bounds, proposal, subviews, cache.gaps)
    }
}

// MARK: Layers

@frozen
nonisolated public struct _ZStackLayout: _VariadicView.UnaryViewRoot, Animatable {
    public var alignment: Alignment
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Body = Never
    @inlinable
    nonisolated public init(alignment: Alignment = .center) { self.alignment = alignment }

    public static func _makeView(
        root: _GraphValue<_ZStackLayout>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs {
        let alignment = root.value.alignment
        return body(_Graph(), inputs).made.gathering { [layered($0, alignment)] }
    }
}

extension _ZStackLayout: Layout {
    public typealias Cache = Void
    public static var layoutProperties: LayoutProperties { return LayoutProperties() }

    public func spacing(subviews: Subviews, cache: inout Cache) -> ViewSpacing {
        return ZStackLayout(alignment: alignment).spacing(subviews: subviews, cache: &cache)
    }
    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize {
        return ZStackLayout(alignment: alignment).sizeThatFits(proposal: proposal, subviews: subviews, cache: &cache)
    }
    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) {
        ZStackLayout(alignment: alignment).placeSubviews(
            in: bounds, proposal: proposal, subviews: subviews, cache: &cache)
    }
}

@frozen
nonisolated public struct ZStack<Content: View>: View {
    @usableFromInline
    package var _tree: _VariadicView.Tree<_ZStackLayout, Content>
    public typealias Body = Never
    @inlinable
    nonisolated public init(alignment: Alignment = .center, @ViewBuilder content: () -> Content) {
        _tree = .init(_ZStackLayout(alignment: alignment)) { content() }
    }

    public static func _makeView(view: _GraphValue<ZStack<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        return _VariadicView.Tree._makeView(view: _GraphValue(view.value._tree), inputs: inputs)
    }
}

@frozen
public struct ZStackLayout: Layout {
    public var alignment: Alignment
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Cache = Void
    @inlinable
    public init(alignment: Alignment = .center) { self.alignment = alignment }

    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize {
        return layers(subviews.map { $0.item }, alignment, proposal).size
    }
    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) {
        let places = layerPlaces(subviews.map { $0.item }, alignment, bounds.size)
        for (view, place) in zip(subviews, places) {
            let corner = place.rectangle.origin
            view.place(at: CGPoint(x: bounds.left + corner.x, y: bounds.top + corner.y), proposal: place.offer)
        }
    }
}

// MARK: Empty room

/// A part that takes all the room along one side, or along both outside of a stack.
private func spacer(_ least: CGFloat?, _ axis: Axis?) -> Item {
    let least = least ?? ViewSpacing.usual
    var item = Item(
        size: { offer in
            CGSize(
                width: axis == .vertical ? 0 : max(offer.width ?? least, least),
                height: axis == .horizontal ? 0 : max(offer.height ?? least, least))
        }, place: { _, _, _ in })
    if axis != .vertical { item.spacing.take(.zero, .horizontal) }
    if axis != .horizontal { item.spacing.take(.zero, .vertical) }
    item.traits[ObjectIdentifier(LayoutPriorityTraitKey.self)] = Kept(value: -Double.infinity)
    return item
}

@frozen
public struct Spacer {
    public var minLength: CGFloat?
    public typealias Body = Never
    @inlinable
    public init(minLength: CGFloat? = nil) { self.minLength = minLength }
}

extension Spacer: View {
    nonisolated public static func _makeView(view: _GraphValue<Spacer>, inputs: _ViewInputs) -> _ViewOutputs {
        let (least, axis) = (view.value.minLength, inputs.around.axis)
        return _ViewOutputs { [spacer(least, axis)] }
    }
}

@frozen
public struct _HSpacer {
    public var minWidth: CGFloat?
    public typealias Body = Never
    @inlinable
    public init(minWidth: CGFloat? = nil) { self.minWidth = minWidth }
}

extension _HSpacer: View {
    nonisolated public static func _makeView(view: _GraphValue<_HSpacer>, inputs: _ViewInputs) -> _ViewOutputs {
        let least = view.value.minWidth
        return _ViewOutputs { [spacer(least, .horizontal)] }
    }
}

@frozen
public struct _VSpacer {
    public var minHeight: CGFloat?
    public typealias Body = Never
    @inlinable
    public init(minHeight: CGFloat? = nil) { self.minHeight = minHeight }
}

extension _VSpacer: View {
    nonisolated public static func _makeView(view: _GraphValue<_VSpacer>, inputs: _ViewInputs) -> _ViewOutputs {
        let least = view.value.minHeight
        return _ViewOutputs { [spacer(least, .vertical)] }
    }
}
