// The parts of the screen that a phone or a program's own bars cover: views keep out of them, unless they ask not to.
//
// Used by programs. Uses `Look.room`, which goes along with each layout.
//
// Main parts, in order: `SafeRoom`, reaching under what is covered, covering an edge with a view, and covering
// nothing but keeping room.

import CoreGraphics

/// The room that is left, and all there is with what is covered.
struct SafeRoom {
    var inner: CGRect
    var outer: CGRect

    func moved(_ x: CGFloat, _ y: CGFloat) -> SafeRoom {
        return SafeRoom(inner: inner.moved(x, y), outer: outer.moved(x, y))
    }

    /// The same for what is laid out the other way round in `rectangle`.
    func mirrored(in rectangle: CGRect) -> SafeRoom {
        func mirror(_ part: CGRect) -> CGRect {
            return CGRect(
                rectangle.left + rectangle.right - part.right, part.top, part.size.width, part.size.height)
        }
        return SafeRoom(inner: mirror(inner), outer: mirror(outer))
    }

    /// How far `rectangle` is from the end of all room, on the sides where it reaches what is covered.
    func insets(of rectangle: CGRect) -> EdgeInsets {
        let near: CGFloat = 0.01
        return EdgeInsets(
            top: rectangle.top <= inner.top + near ? max(rectangle.top - outer.top, 0) : 0,
            leading: rectangle.left <= inner.left + near ? max(rectangle.left - outer.left, 0) : 0,
            bottom: rectangle.bottom >= inner.bottom - near ? max(outer.bottom - rectangle.bottom, 0) : 0,
            trailing: rectangle.right >= inner.right - near ? max(outer.right - rectangle.right, 0) : 0)
    }

    /// The same where nothing counts as covered along `edges`.
    func ignoring(_ edges: Edge.Set) -> SafeRoom {
        var insets = outer.insets(to: inner)
        for edge in Edge.allCases where edges.contains(Edge.Set(edge)) { insets[edge] = 0 }
        return SafeRoom(inner: outer.inset(by: insets), outer: outer)
    }
}

extension EdgeInsets {
    subscript(edge: Edge) -> CGFloat {
        get {
            switch edge {
            case .top: return top
            case .leading: return leading
            case .bottom: return bottom
            case .trailing: return trailing
            }
        }
        set {
            switch edge {
            case .top: top = newValue
            case .leading: leading = newValue
            case .bottom: bottom = newValue
            case .trailing: trailing = newValue
            }
        }
    }

    static func + (first: EdgeInsets, second: EdgeInsets) -> EdgeInsets {
        return EdgeInsets(
            top: first.top + second.top, leading: first.leading + second.leading,
            bottom: first.bottom + second.bottom, trailing: first.trailing + second.trailing)
    }

    static prefix func - (insets: EdgeInsets) -> EdgeInsets {
        return EdgeInsets(
            top: -insets.top, leading: -insets.leading, bottom: -insets.bottom, trailing: -insets.trailing)
    }
}

extension CGRect {
    func inset(by insets: EdgeInsets) -> CGRect {
        return CGRect(
            left + insets.leading, top + insets.top, size.width - insets.width, size.height - insets.height)
    }

    func insets(to inner: CGRect) -> EdgeInsets {
        return EdgeInsets(
            top: inner.top - top, leading: inner.left - left, bottom: bottom - inner.bottom,
            trailing: right - inner.right)
    }
}

extension Item {
    /// The same part, reaching to the end of all room along `edges` where it touches what is covered.
    func reaching(_ edges: Edge.Set, _ alignment: Alignment = .center) -> Item {
        return placed { [self] whole, look, host, place in
            guard let room = look.room else { return place(whole, look, host) }
            let insets = room.insets(of: whole.rectangle).only(edges)
            var look = look
            look.room = room.ignoring(edges)
            guard insets != EdgeInsets() else { return place(whole, look, host) }
            let reached = whole.rectangle.inset(by: -insets)
            place(aligned(self, ProposedViewSize(reached.size), in: reached, alignment), look, host)
        }
    }

    /// The same part as large as before, but with `insets` of it covered.
    func covered(_ insets: EdgeInsets) -> Item {
        var changed = changed(
            size: { offer, item in
                let inner = ProposedViewSize(
                    width: offer.width.map { max($0 - insets.width, 0) },
                    height: offer.height.map { max($0 - insets.height, 0) })
                let size = item.size(inner)
                return CGSize(width: size.width + insets.width, height: size.height + insets.height)
            },
            place: { whole, item in
                let inner = whole.rectangle.inset(by: insets)
                let offer = ProposedViewSize(
                    width: whole.offer.width.map { max($0 - insets.width, 0) },
                    height: whole.offer.height.map { max($0 - insets.height, 0) })
                return Place(inner, offer)
            })
        changed.guide = { _, _ in nil }
        return changed.placed { whole, look, host, place in
            var look = look
            look.room = look.covering(whole.rectangle, insets)
            place(whole, look, host)
        }
    }
}

extension Look {
    /// The room when `insets` of `rectangle` are covered too.
    fileprivate func covering(_ rectangle: CGRect, _ insets: EdgeInsets) -> SafeRoom {
        let around = room?.insets(of: rectangle) ?? EdgeInsets()
        return SafeRoom(inner: rectangle.inset(by: insets), outer: rectangle.inset(by: -around))
    }
}

// MARK: Reaching under

@frozen
nonisolated public struct _SafeAreaIgnoringLayout: ViewModifier {
    public var edges: Edge.Set
    public typealias Body = Never
    @inlinable
    nonisolated public init(edges: Edge.Set = .all) { self.edges = edges }
    public static func _makeView(
        modifier: _GraphValue<_SafeAreaIgnoringLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let edges = modifier.value.edges
        return body(_Graph(), inputs).changing { $0.reaching(edges) }
    }
}

@frozen
nonisolated public struct _SafeAreaRegionsIgnoringLayout: ViewModifier {
    public var regions: SafeAreaRegions
    public var edges: Edge.Set
    public typealias Body = Never
    @inlinable
    nonisolated package init(regions: SafeAreaRegions, edges: Edge.Set) {
        self.regions = regions
        self.edges = edges
    }
    public static func _makeView(
        modifier: _GraphValue<_SafeAreaRegionsIgnoringLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let edges = modifier.value.regions.contains(.container) ? modifier.value.edges : []
        return body(_Graph(), inputs).changing { $0.reaching(edges) }
    }
}

@frozen
nonisolated public struct _AligningSafeAreaRegionsIgnoringLayout2: ViewModifier, Animatable {
    @usableFromInline
    internal var regions: SafeAreaRegions
    @usableFromInline
    internal var edges: Edge.Set
    @usableFromInline
    internal var explicitAlignment: Alignment?
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Body = Never
    @inlinable
    nonisolated package init(regions: SafeAreaRegions, edges: Edge.Set, alignment: Alignment?) {
        self.regions = regions
        self.edges = edges
        self.explicitAlignment = alignment
    }
    public static func _makeView(
        modifier: _GraphValue<_AligningSafeAreaRegionsIgnoringLayout2>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let edges = modifier.value.regions.contains(.container) ? modifier.value.edges : []
        let alignment = modifier.value.explicitAlignment ?? .center
        return body(_Graph(), inputs).changing { $0.reaching(edges, alignment) }
    }
}

extension View {
    @inlinable
    nonisolated public func ignoresSafeArea(
        _ regions: SafeAreaRegions = .all, edges: Edge.Set = .all, alignment: Alignment?
    ) -> some View {
        return modifier(_AligningSafeAreaRegionsIgnoringLayout2(regions: regions, edges: edges, alignment: alignment))
    }

    @inlinable
    nonisolated public func edgesIgnoringSafeArea(_ edges: Edge.Set) -> some View {
        return modifier(_SafeAreaIgnoringLayout(edges: edges))
    }
    @inlinable
    nonisolated public func ignoresSafeArea(
        _ regions: SafeAreaRegions = .all, edges: Edge.Set = .all
    ) -> some View { return modifier(_SafeAreaRegionsIgnoringLayout(regions: regions, edges: edges)) }
}

// MARK: Covering

/// Puts a view over one edge, and has the changed view keep out from under it.
@frozen
nonisolated public struct _InsetViewModifier<Content: View>: ViewModifier {
    @usableFromInline
    internal var content: Content
    @usableFromInline
    internal var properties: (regions: SafeAreaRegions, spacing: CGFloat?, edge: Edge, alignmentKey: AlignmentKey)
    public typealias Body = Never
    @inlinable
    nonisolated package init(
        content: Content, edge: Edge, regions: SafeAreaRegions, spacing: CGFloat?, alignmentKey: AlignmentKey
    ) {
        self.content = content
        properties = (regions, spacing, edge, alignmentKey)
    }

    public static func _makeView(
        modifier: _GraphValue<_InsetViewModifier<Content>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let properties = modifier.value.properties
        let made = body(_Graph(), inputs)
        var beside = inputs
        beside.around = beside.around.alone
        let bar = make(modifier.value.content, "bar", beside)
        let both = made.gathering { items in
            let bar = layered(bar.items(), .center)
            return items.map {
                besides($0, bar, properties.edge, properties.spacing ?? ViewSpacing.usual, properties.alignmentKey)
            }
        }
        return _ViewOutputs(entries: both.entries, preferences: { made.preferences($0) + bar.preferences($0) })
    }
}

/// `base` with `bar` along one of its edges, on top of what reaches under it.
private func besides(_ base: Item, _ bar: Item, _ edge: Edge, _ spacing: CGFloat, _ line: AlignmentKey) -> Item {
    let isDown = edge == .top || edge == .bottom
    let alignment =
        isDown
        ? Alignment(horizontal: HorizontalAlignment(key: line), vertical: edge == .top ? .top : .bottom)
        : Alignment(horizontal: edge == .leading ? .leading : .trailing, vertical: VerticalAlignment(key: line))
    func insets(_ offer: ProposedViewSize) -> (EdgeInsets, bar: CGSize) {
        let size = bar.size(offer)
        var insets = EdgeInsets()
        insets[edge] = (isDown ? size.height : size.width) + spacing
        return (insets, size)
    }
    let size = { (offer: ProposedViewSize) -> CGSize in
        let (insets, bar) = insets(offer)
        let size = base.covered(insets).size(offer)
        return CGSize(width: max(size.width, bar.width), height: max(size.height, bar.height))
    }
    var both = Item(size: size) { whole, look, host in
        let covered = base.covered(insets(whole.offer).0)
        let middle =
            isDown
            ? Alignment(horizontal: HorizontalAlignment(key: line), vertical: .center)
            : Alignment(horizontal: .center, vertical: VerticalAlignment(key: line))
        covered.place(aligned(covered, whole.offer, in: whole.rectangle, middle), look, host)
        bar.place(aligned(bar, whole.offer, in: whole.rectangle, alignment), look, host)
    }
    (both.traits, both.spacing, both.identities, both.section) =
        (base.traits, base.spacing, base.identities, base.section)
    return both
}

extension View {
    @inlinable
    nonisolated public func safeAreaInset<Bar: View>(
        edge: VerticalEdge, alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil,
        @ViewBuilder content: () -> Bar
    ) -> some View {
        return modifier(
            _InsetViewModifier(
                content: content(), edge: Edge(vertical: edge), regions: .container, spacing: spacing,
                alignmentKey: alignment.key))
    }
    @inlinable
    nonisolated public func safeAreaInset<Bar: View>(
        edge: HorizontalEdge, alignment: VerticalAlignment = .center, spacing: CGFloat? = nil,
        @ViewBuilder content: () -> Bar
    ) -> some View {
        return modifier(
            _InsetViewModifier(
                content: content(), edge: Edge(horizontal: edge), regions: .container, spacing: spacing,
                alignmentKey: alignment.key))
    }
}

// MARK: Keeping room

@usableFromInline
nonisolated internal struct SafeAreaPaddingModifier: ViewModifier {
    let edges: Edge.Set
    let insets: EdgeInsets?
    /// The room an iPhone keeps where nobody says how much.
    private static let usual: CGFloat = 16

    @usableFromInline
    nonisolated internal init(edges: Edge.Set, insets: EdgeInsets?) {
        self.edges = edges
        self.insets = insets
    }

    @usableFromInline
    nonisolated internal func body(content: Content) -> some View {
        return content.modifier(
            CoveringModifier(insets: (insets ?? EdgeInsets(_all: SafeAreaPaddingModifier.usual)).only(edges)))
    }
}

private struct CoveringModifier: ViewModifier, Animatable {
    var insets: EdgeInsets
    typealias Body = Never
    nonisolated init(insets: EdgeInsets) { self.insets = insets }
    nonisolated var animatableData: EdgeInsets.AnimatableData {
        get { return insets.animatableData }
        set { insets.animatableData = newValue }
    }
    nonisolated static func _makeView(
        modifier: _GraphValue<CoveringModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let insets = moved(modifier.value, inputs, "insets").insets
        return body(_Graph(), inputs).changing { $0.covered(insets) }
    }
}

extension View {
    @export(implementation)
    nonisolated public func safeAreaPadding(_ insets: EdgeInsets) -> some View {
        return modifier(SafeAreaPaddingModifier(edges: .all, insets: insets))
    }
    @export(implementation)
    nonisolated public func safeAreaPadding(_ edges: Edge.Set = .all, _ length: CGFloat? = nil) -> some View {
        return modifier(SafeAreaPaddingModifier(edges: edges, insets: length.map { EdgeInsets(_all: $0) }))
    }
    @export(implementation)
    nonisolated public func safeAreaPadding(_ length: CGFloat) -> some View { return safeAreaPadding(.all, length) }

    @MainActor
    @preconcurrency
    public func _safeAreaInsets(_ insets: EdgeInsets) -> some View { return modifier(CoveringModifier(insets: insets)) }
}
