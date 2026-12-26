// `Layout`: a program's own way, or one of SwiftUI's, to give many views their sizes and places.
//
// Used by stacks, grids and programs' own layouts. Uses `Item`, of which each view inside has one.
//
// Main parts, in order: what a layout sees of the views inside, the protocol, `arranged`, which runs
// it, `_LayoutRoot`, and `AnyLayout`.

import CoreGraphics

public protocol LayoutValueKey {
    associatedtype Value
    static var defaultValue: Value { get }
}

/// Keeps a view's value for a layout among its traits.
@frozen
public struct _LayoutTrait<Key: LayoutValueKey>: _ViewTraitKey {
    public static var defaultValue: Key.Value { return Key.defaultValue }
}

extension View {
    @inlinable
    nonisolated public func layoutValue<Key: LayoutValueKey>(key: Key.Type, value: Key.Value) -> some View {
        return _trait(_LayoutTrait<Key>.self, value)
    }
}

/// Where a layout put the views it was asked to place.
private final class Placements {
    var places: [Place?]
    init(_ count: Int) { places = Array(repeating: nil, count: count) }
}

/// One view inside a layout, as that layout sees it.
public struct LayoutSubview: Equatable {
    let item: Item
    let index: Int
    fileprivate let placements: Placements

    public func _trait<Key: _ViewTraitKey>(key: Key.Type) -> Key.Value { return item.trait(key) }
    public subscript<Key: LayoutValueKey>(key: Key.Type) -> Key.Value { return item.trait(_LayoutTrait<Key>.self) }
    public var priority: Double { return item.trait(LayoutPriorityTraitKey.self) }
    public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize { return item.size(proposal) }
    public func dimensions(in proposal: ProposedViewSize) -> ViewDimensions { return item.dimensions(proposal) }
    public var spacing: ViewSpacing { return item.spacing }
    public var containerValues: ContainerValues { return ContainerValues(of: item) }

    public func place(at position: CGPoint, anchor: UnitPoint = .topLeading, proposal: ProposedViewSize) {
        let size = item.size(proposal)
        let corner = CGPoint(x: position.x - size.width * anchor.x, y: position.y - size.height * anchor.y)
        placements.places[index] = Place(CGRect(origin: corner, size: size), proposal)
    }

    public static func == (first: LayoutSubview, second: LayoutSubview) -> Bool {
        return first.placements === second.placements && first.index == second.index
    }
}

/// The views inside a layout, or some of them.
public struct LayoutSubviews: Equatable, RandomAccessCollection, @unchecked Sendable {
    public typealias SubSequence = LayoutSubviews
    public typealias Element = LayoutSubview
    public typealias Index = Int
    public var layoutDirection: LayoutDirection
    private var views: [LayoutSubview]

    init(_ items: [Item], _ layoutDirection: LayoutDirection) {
        self.layoutDirection = layoutDirection
        let placements = Placements(items.count)
        views = items.enumerated().map { LayoutSubview(item: $1, index: $0, placements: placements) }
    }

    /// The places given so far, in the order of the views.
    fileprivate var places: [Place?] { return views.first?.placements.places ?? [] }

    public var startIndex: Int { return 0 }
    public var endIndex: Int { return views.count }
    public subscript(index: Int) -> LayoutSubview { return views[index] }
    public subscript(bounds: Range<Int>) -> LayoutSubviews { return self[Array(bounds)] }
    public subscript<Indices: Sequence>(indices: Indices) -> LayoutSubviews where Indices.Element == Int {
        var some = self
        some.views = indices.map { views[$0] }
        return some
    }
}

public struct LayoutProperties: Sendable {
    public var stackOrientation: Axis?
    public init() {}
}

@preconcurrency
public protocol Layout: Sendable, Animatable {
    static var layoutProperties: LayoutProperties { get }
    associatedtype Cache = Void
    typealias Subviews = LayoutSubviews
    func makeCache(subviews: Subviews) -> Cache
    func updateCache(_ cache: inout Cache, subviews: Subviews)
    func spacing(subviews: Subviews, cache: inout Cache) -> ViewSpacing
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize
    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache)
    func explicitAlignment(
        of guide: HorizontalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews,
        cache: inout Cache
    ) -> CGFloat?
    func explicitAlignment(
        of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews,
        cache: inout Cache
    ) -> CGFloat?
    static func _makeLayoutView(
        root: _GraphValue<Self>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs
}

extension Layout {
    public static var layoutProperties: LayoutProperties { return LayoutProperties() }

    public func updateCache(_ cache: inout Cache, subviews: Subviews) { cache = makeCache(subviews: subviews) }

    public func explicitAlignment(
        of guide: HorizontalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews,
        cache: inout Cache
    ) -> CGFloat? { return nil }

    public func explicitAlignment(
        of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews,
        cache: inout Cache
    ) -> CGFloat? { return nil }

    public func spacing(subviews: Subviews, cache: inout Cache) -> ViewSpacing {
        guard let first = subviews.first else { return ViewSpacing() }
        return subviews.dropFirst().reduce(first.spacing) { $0.union($1.spacing) }
    }

    public static func _makeLayoutView(
        root: _GraphValue<Self>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs {
        let layout = moved(root.value, inputs, "layout")
        var inside = inputs
        inside.around.axis = (layout as? AnyLayout)?.storage.axis ?? layoutProperties.stackOrientation
        let marksTargets = inside.around.isMarkingTargets
        inside.around.isMarkingTargets = false
        return body(_Graph(), inside).made.gathering { items in
            let items = marksTargets ? items.map { $0.marked(inputs.around.scrolled) } : items
            var whole = arranged(items, layout, inputs)
            // A stack with one view in it matters as much as that view does.
            let staying = items.filter { !$0.isLeaving }
            if staying.isEmpty || staying.count == 1 && layout is any Stacking {
                let priority = staying.first?.trait(LayoutPriorityTraitKey.self) ?? -Double.infinity
                whole.traits[ObjectIdentifier(LayoutPriorityTraitKey.self)] = Kept(value: priority)
            }
            return [whole]
        }
    }

    @export(implementation)
    @_disfavoredOverload
    public func callAsFunction<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        return _VariadicView.Tree(_LayoutRoot(self)) { content() }
    }
}

extension Layout where Cache == () {
    public func makeCache(subviews: Subviews) -> Cache { return () }
}

/// SwiftUI's own stacks.
protocol Stacking: Layout {}

/// Places `items` where `places` say, the lowest first. Those on their way out know their own.
func placeAll(_ items: [Item], _ places: [Place], _ look: Look, _ host: PartsView) {
    // `sorted` may swap equal ones; their order decides then.
    let order = items.indices.sorted {
        (items[$0].trait(ZIndexTraitKey.self), $0) < (items[$1].trait(ZIndexTraitKey.self), $1)
    }
    for index in order { items[index].place(places[index], look, host) }
}

/// A layout with the views in it, for one arranging of the screen.
private final class LaidOut<Kind: Layout> {
    let layout: Kind
    let items: [Item]
    let staying: LayoutSubviews
    var cache: Kind.Cache

    init(_ layout: Kind, _ items: [Item], _ inputs: _ViewInputs) {
        self.layout = layout
        self.items = items
        staying = LayoutSubviews(items.filter { !$0.isLeaving }, inputs.environment.layoutDirection)
        if var known: Kept<Kind.Cache> = inputs.node.kept["cache"] as? Kept<Kind.Cache> {
            layout.updateCache(&known.value, subviews: staying)
            cache = known.value
        } else {
            cache = layout.makeCache(subviews: staying)
        }
        inputs.node.kept["cache"] = Kept(value: cache)
    }

    func size(_ offer: ProposedViewSize) -> CGSize {
        return layout.sizeThatFits(proposal: offer, subviews: staying, cache: &cache)
    }

    func places(in bounds: CGRect, _ offer: ProposedViewSize) -> [Place] {
        guard !staying.isEmpty else { return [] }
        layout.placeSubviews(in: bounds, proposal: offer, subviews: staying, cache: &cache)
        // One that wasn't placed lies in the middle.
        return zip(staying, staying.places).map { view, known in
            known ?? aligned(view.item, offer, in: bounds, .center)
        }
    }

    func place(_ whole: Place, _ look: Look, _ host: PartsView) {
        var next = places(in: whole.rectangle, whole.offer).makeIterator()
        placeAll(items, items.map { $0.isLeaving ? .nowhere : next.next() ?? .nowhere }, look, host)
    }

    func guide(_ key: AlignmentKey, _ size: CGSize) -> CGFloat? {
        let (bounds, offer) = (CGRect(origin: .zero, size: size), ProposedViewSize(size))
        let own =
            key.isVertical
            ? layout.explicitAlignment(
                of: VerticalAlignment(key: key), in: bounds, proposal: offer, subviews: staying, cache: &cache)
            : layout.explicitAlignment(
                of: HorizontalAlignment(key: key), in: bounds, proposal: offer, subviews: staying, cache: &cache)
        guard own == nil, !key.isOwn else { return own }
        return innerGuide(key, staying.map { $0.item }, places(in: bounds, offer))
    }
}

/// Where the guides of the parts inside put the guide of the whole.
func innerGuide(_ key: AlignmentKey, _ items: [Item], _ places: [Place]) -> CGFloat? {
    return combinedGuide(
        key,
        zip(items, places).compactMap { item, place in
            item.guide(key, place.rectangle.size).map {
                $0 + (key.isVertical ? place.rectangle.top : place.rectangle.left)
            }
        })
}

/// All of `items` as one, laid out by `layout`.
func arranged<Kind: Layout>(_ items: [Item], _ layout: Kind, _ inputs: _ViewInputs) -> Item {
    let laidOut = LaidOut(layout, items, inputs)
    var item = Item(size: laidOut.size, place: laidOut.place)
    item.guide = laidOut.guide
    item.spacing = layout.spacing(subviews: laidOut.staying, cache: &laidOut.cache)
    return item
}

@frozen
nonisolated public struct _LayoutRoot<Kind: Layout>: _VariadicView.UnaryViewRoot {
    @usableFromInline
    internal var layout: Kind
    public typealias Body = Never
    @inlinable
    nonisolated package init(_ layout: Kind) { self.layout = layout }

    public static func _makeView(
        root: _GraphValue<_LayoutRoot<Kind>>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs { return Kind._makeLayoutView(root: _GraphValue(root.value.layout), inputs: inputs, body: body) }
}

// MARK: A layout of any kind

/// The numbers of a layout whose kind is only known while running.
@frozen
public struct _AnyAnimatableData: VectorArithmetic {
    package var vtable: _AnyAnimatableDataVTable.Type
    package var value: Any

    init<Value: VectorArithmetic>(_ value: Value) {
        vtable = VectorTable<Value>.self
        self.value = value
    }

    public static var zero: _AnyAnimatableData { return _AnyAnimatableData(EmptyAnimatableData()) }
    public static func == (first: _AnyAnimatableData, second: _AnyAnimatableData) -> Bool {
        return first.vtable == second.vtable && first.vtable.isSame(first.value, second.value)
    }
    public static func += (first: inout _AnyAnimatableData, second: _AnyAnimatableData) {
        guard first.vtable == second.vtable else {
            if first.vtable == VectorTable<EmptyAnimatableData>.self { first = second }
            return
        }
        first.vtable.add(&first.value, second.value)
    }
    public static func -= (first: inout _AnyAnimatableData, second: _AnyAnimatableData) {
        var less = second
        less.scale(by: -1)
        first += less
    }
    @_transparent
    public static func + (first: _AnyAnimatableData, second: _AnyAnimatableData) -> _AnyAnimatableData {
        var sum = first
        sum += second
        return sum
    }
    @_transparent
    public static func - (first: _AnyAnimatableData, second: _AnyAnimatableData) -> _AnyAnimatableData {
        var rest = first
        rest -= second
        return rest
    }
    public mutating func scale(by factor: Double) { vtable.scale(&value, factor) }
    public var magnitudeSquared: Double { return vtable.magnitude(value) }
}

@usableFromInline
package class _AnyAnimatableDataVTable {
    class func isSame(_ first: Any, _ second: Any) -> Bool { return true }
    class func add(_ first: inout Any, _ second: Any) {}
    class func scale(_ value: inout Any, _ factor: Double) {}
    class func magnitude(_ value: Any) -> Double { return 0 }
}

private final class VectorTable<Value: VectorArithmetic>: _AnyAnimatableDataVTable {
    override class func isSame(_ first: Any, _ second: Any) -> Bool { return first as? Value == second as? Value }
    override class func add(_ first: inout Any, _ second: Any) {
        guard let one = first as? Value, let other = second as? Value else { return }
        first = one + other
    }
    override class func scale(_ value: inout Any, _ factor: Double) {
        guard let known = value as? Value else { return }
        value = known.scaled(by: factor)
    }
    override class func magnitude(_ value: Any) -> Double { return (value as? Value)?.magnitudeSquared ?? 0 }
}

@usableFromInline
class AnyLayoutBox {
    var numbers: _AnyAnimatableData {
        get { return .zero }
        set {}
    }
    var axis: Axis? { return nil }
    func copy() -> AnyLayoutBox { return self }
    func makeCache(_ views: LayoutSubviews) -> Any { return () }
    func updateCache(_ cache: inout Any, _ views: LayoutSubviews) {}
    func spacing(_ views: LayoutSubviews, _ cache: inout Any) -> ViewSpacing { return ViewSpacing() }
    func size(_ offer: ProposedViewSize, _ views: LayoutSubviews, _ cache: inout Any) -> CGSize { return .zero }
    func place(_ bounds: CGRect, _ offer: ProposedViewSize, _ views: LayoutSubviews, _ cache: inout Any) {}
    func guide(
        _ key: AlignmentKey, _ bounds: CGRect, _ offer: ProposedViewSize, _ views: LayoutSubviews, _ cache: inout Any
    ) -> CGFloat? { return nil }
}

private final class LayoutBox<Kind: Layout>: AnyLayoutBox {
    private var layout: Kind
    init(_ layout: Kind) { self.layout = layout }

    override var numbers: _AnyAnimatableData {
        get { return _AnyAnimatableData(layout.animatableData) }
        set { if let numbers = newValue.value as? Kind.AnimatableData { layout.animatableData = numbers } }
    }
    override var axis: Axis? { return Kind.layoutProperties.stackOrientation }
    override func copy() -> AnyLayoutBox { return LayoutBox(layout) }

    /// Runs `work` with the cache in its own type.
    private func with<Answer>(_ cache: inout Any, _ views: LayoutSubviews, _ work: (inout Kind.Cache) -> Answer)
        -> Answer
    {
        var own = (cache as? Kept<Kind.Cache>)?.value ?? layout.makeCache(subviews: views)
        defer { cache = Kept(value: own) }
        return work(&own)
    }

    override func makeCache(_ views: LayoutSubviews) -> Any { return Kept(value: layout.makeCache(subviews: views)) }
    override func updateCache(_ cache: inout Any, _ views: LayoutSubviews) {
        with(&cache, views) { layout.updateCache(&$0, subviews: views) }
    }
    override func spacing(_ views: LayoutSubviews, _ cache: inout Any) -> ViewSpacing {
        return with(&cache, views) { layout.spacing(subviews: views, cache: &$0) }
    }
    override func size(_ offer: ProposedViewSize, _ views: LayoutSubviews, _ cache: inout Any) -> CGSize {
        return with(&cache, views) { layout.sizeThatFits(proposal: offer, subviews: views, cache: &$0) }
    }
    override func place(_ bounds: CGRect, _ offer: ProposedViewSize, _ views: LayoutSubviews, _ cache: inout Any) {
        with(&cache, views) { layout.placeSubviews(in: bounds, proposal: offer, subviews: views, cache: &$0) }
    }
    override func guide(
        _ key: AlignmentKey, _ bounds: CGRect, _ offer: ProposedViewSize, _ views: LayoutSubviews, _ cache: inout Any
    ) -> CGFloat? {
        return with(&cache, views) {
            key.isVertical
                ? layout.explicitAlignment(
                    of: VerticalAlignment(key: key), in: bounds, proposal: offer, subviews: views, cache: &$0)
                : layout.explicitAlignment(
                    of: HorizontalAlignment(key: key), in: bounds, proposal: offer, subviews: views, cache: &$0)
        }
    }
}

@frozen
public struct AnyLayout: Layout, @unchecked Sendable {
    internal var storage: AnyLayoutBox

    public struct Cache: @unchecked Sendable {
        fileprivate var value: Any
    }

    public typealias AnimatableData = _AnyAnimatableData

    public init<Kind: Layout>(_ layout: Kind) { storage = (layout as? AnyLayout)?.storage ?? LayoutBox(layout) }

    public func makeCache(subviews: Subviews) -> Cache { return Cache(value: storage.makeCache(subviews)) }
    public func updateCache(_ cache: inout Cache, subviews: Subviews) { storage.updateCache(&cache.value, subviews) }
    public func spacing(subviews: Subviews, cache: inout Cache) -> ViewSpacing {
        return storage.spacing(subviews, &cache.value)
    }
    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize {
        return storage.size(proposal, subviews, &cache.value)
    }
    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) {
        storage.place(bounds, proposal, subviews, &cache.value)
    }
    public func explicitAlignment(
        of guide: HorizontalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews,
        cache: inout Cache
    ) -> CGFloat? { return storage.guide(guide.key, bounds, proposal, subviews, &cache.value) }
    public func explicitAlignment(
        of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews,
        cache: inout Cache
    ) -> CGFloat? { return storage.guide(guide.key, bounds, proposal, subviews, &cache.value) }
    public var animatableData: _AnyAnimatableData {
        get { return storage.numbers }
        set {
            storage = storage.copy()
            storage.numbers = newValue
        }
    }
}
