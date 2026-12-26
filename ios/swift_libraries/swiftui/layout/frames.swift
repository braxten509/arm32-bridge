// Sizes, borders and places a program gives its views, and what lies over or behind them.
//
// Used by programs' views, which hold these types themselves: their fields lie as on an iPhone.
// Uses `Item`, which each of these changes.
//
// Main parts, in order: the two frames, room around a view, its own place and size, its shape, and
// what is shown with it.

import CoreGraphics

@frozen
nonisolated public struct _FrameLayout: ViewModifier, Animatable {
    internal let width: CGFloat?
    internal let height: CGFloat?
    internal let alignment: Alignment
    public typealias Body = Never
    public typealias AnimatableData = EmptyAnimatableData
    @usableFromInline
    nonisolated package init(width: CGFloat?, height: CGFloat?, alignment: Alignment) {
        (self.width, self.height, self.alignment) = (width, height, alignment)
    }
    public static func _makeView(
        modifier: _GraphValue<_FrameLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let frame = modifier.value
        return body(_Graph(), inputs).changing {
            framed($0, width: frame.width, height: frame.height, frame.alignment)
        }
    }
}

@frozen
nonisolated public struct _FlexFrameLayout: ViewModifier, Animatable {
    internal let minWidth: CGFloat?
    internal let idealWidth: CGFloat?
    internal let maxWidth: CGFloat?
    internal let minHeight: CGFloat?
    internal let idealHeight: CGFloat?
    internal let maxHeight: CGFloat?
    internal let alignment: Alignment
    public typealias Body = Never
    public typealias AnimatableData = EmptyAnimatableData
    @usableFromInline
    nonisolated package init(
        minWidth: CGFloat? = nil, idealWidth: CGFloat? = nil, maxWidth: CGFloat? = nil, minHeight: CGFloat? = nil,
        idealHeight: CGFloat? = nil, maxHeight: CGFloat? = nil, alignment: Alignment
    ) {
        (self.minWidth, self.idealWidth, self.maxWidth) = (minWidth, idealWidth, maxWidth)
        (self.minHeight, self.idealHeight, self.maxHeight) = (minHeight, idealHeight, maxHeight)
        self.alignment = alignment
    }
    public static func _makeView(
        modifier: _GraphValue<_FlexFrameLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let frame = modifier.value
        let width = Limits(least: frame.minWidth, ideal: frame.idealWidth, most: frame.maxWidth)
        let height = Limits(least: frame.minHeight, ideal: frame.idealHeight, most: frame.maxHeight)
        return body(_Graph(), inputs).changing { framed($0, width, height, frame.alignment) }
    }
}

extension View {
    @inlinable
    nonisolated public func frame(
        width: CGFloat? = nil, height: CGFloat? = nil, alignment: Alignment = .center
    ) -> some View { return modifier(_FrameLayout(width: width, height: height, alignment: alignment)) }
    @inlinable
    nonisolated public func frame(
        minWidth: CGFloat? = nil, idealWidth: CGFloat? = nil, maxWidth: CGFloat? = nil, minHeight: CGFloat? = nil,
        idealHeight: CGFloat? = nil, maxHeight: CGFloat? = nil, alignment: Alignment = .center
    ) -> some View {
        return modifier(
            _FlexFrameLayout(
                minWidth: minWidth, idealWidth: idealWidth, maxWidth: maxWidth, minHeight: minHeight,
                idealHeight: idealHeight, maxHeight: maxHeight, alignment: alignment))
    }
}

extension View {
    @available(*, deprecated, message: "Please pass one or more parameters.")
    @inlinable
    nonisolated public func frame() -> some View { return frame(width: nil, height: nil, alignment: .center) }
}

// MARK: Room around a view

@frozen
nonisolated public struct _PaddingLayout: ViewModifier, Animatable {
    public var edges: Edge.Set
    public var insets: EdgeInsets?
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Body = Never
    @inlinable
    nonisolated public init(edges: Edge.Set = .all, insets: EdgeInsets?) {
        self.edges = edges
        self.insets = insets
    }

    public static func _makeView(
        modifier: _GraphValue<_PaddingLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let usual = EdgeInsets(top: 16, leading: 16, bottom: 16, trailing: 16)
        let around = (modifier.value.insets ?? usual).only(modifier.value.edges)
        return body(_Graph(), inputs).changing { $0.padded(around) }
    }
}

extension EdgeInsets {
    /// Nothing on edges that are not in `edges`.
    func only(_ edges: Edge.Set) -> EdgeInsets {
        return EdgeInsets(
            top: edges.contains(.top) ? top : 0, leading: edges.contains(.leading) ? leading : 0,
            bottom: edges.contains(.bottom) ? bottom : 0, trailing: edges.contains(.trailing) ? trailing : 0)
    }
    var width: CGFloat { return leading + trailing }
    var height: CGFloat { return top + bottom }
}

extension Item {
    func padded(_ around: EdgeInsets) -> Item {
        func inside(_ offer: ProposedViewSize) -> ProposedViewSize {
            return ProposedViewSize(
                width: offer.width.map { max($0 - around.width, 0) },
                height: offer.height.map { max($0 - around.height, 0) })
        }
        return changed(
            size: { offer, item in
                let size = item.size(inside(offer))
                return CGSize(width: max(size.width + around.width, 0), height: max(size.height + around.height, 0))
            },
            place: { whole, _ in
                let rectangle = whole.rectangle
                return Place(
                    CGRect(
                        rectangle.left + around.leading, rectangle.top + around.top,
                        max(rectangle.size.width - around.width, 0), max(rectangle.size.height - around.height, 0)),
                    inside(whole.offer))
            })
    }
}

extension View {
    @inlinable
    nonisolated public func padding(_ insets: EdgeInsets) -> some View {
        return modifier(_PaddingLayout(insets: insets))
    }
    @inlinable
    nonisolated public func padding(_ edges: Edge.Set = .all, _ length: CGFloat? = nil) -> some View {
        let insets = length.map { EdgeInsets(top: $0, leading: $0, bottom: $0, trailing: $0) }
        return modifier(_PaddingLayout(edges: edges, insets: insets))
    }
    @inlinable
    nonisolated public func padding(_ length: CGFloat) -> some View {
        return modifier(
            _PaddingLayout(insets: EdgeInsets(top: length, leading: length, bottom: length, trailing: length)))
    }
}

// MARK: Its own place and size

@frozen
nonisolated public struct _PositionLayout: ViewModifier, Animatable {
    public var position: CGPoint
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Body = Never
    @inlinable
    nonisolated public init(position: CGPoint) { self.position = position }

    public static func _makeView(
        modifier: _GraphValue<_PositionLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let position = modifier.value.position
        return body(_Graph(), inputs).changing {
            $0.changed(
                size: { offer, item in offer.replacingUnspecifiedDimensions(by: item.size(offer)) },
                place: { whole, item in
                    let size = item.size(whole.offer)
                    let corner = CGPoint(x: position.x - size.width / 2, y: position.y - size.height / 2)
                    return Place(
                        CGRect(origin: corner, size: size).moved(whole.rectangle.left, whole.rectangle.top), whole.offer
                    )
                })
        }
    }
}

@frozen
public struct _FixedSizeLayout: ViewModifier, Animatable {
    @usableFromInline
    internal var horizontal: Bool
    @usableFromInline
    internal var vertical: Bool
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Body = Never
    @inlinable
    public init(horizontal: Bool = true, vertical: Bool = true) {
        self.horizontal = horizontal
        self.vertical = vertical
    }

    nonisolated public static func _makeView(
        modifier: _GraphValue<_FixedSizeLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (isWide, isHigh) = (modifier.value.horizontal, modifier.value.vertical)
        func ideal(_ offer: ProposedViewSize) -> ProposedViewSize {
            return ProposedViewSize(width: isWide ? nil : offer.width, height: isHigh ? nil : offer.height)
        }
        return body(_Graph(), inputs).changing {
            $0.changed(
                size: { offer, item in item.size(ideal(offer)) },
                place: { whole, item in centered(item, ideal(whole.offer), in: whole.rectangle) })
        }
    }
}

extension View {
    @inlinable
    nonisolated public func position(_ position: CGPoint) -> some View {
        return modifier(_PositionLayout(position: position))
    }
    @inlinable
    nonisolated public func position(x: CGFloat = 0, y: CGFloat = 0) -> some View {
        return position(CGPoint(x: x, y: y))
    }
    @inlinable
    nonisolated public func fixedSize(horizontal: Bool, vertical: Bool) -> some View {
        return modifier(_FixedSizeLayout(horizontal: horizontal, vertical: vertical))
    }
    @inlinable
    nonisolated public func fixedSize() -> some View { return fixedSize(horizontal: true, vertical: true) }
}

// MARK: Its shape

@frozen
public enum ContentMode: Hashable, CaseIterable {
    case fit
    case fill
}

@frozen
nonisolated public struct _AspectRatioLayout: ViewModifier, Animatable {
    public var aspectRatio: CGFloat?
    public var contentMode: ContentMode
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Body = Never
    @inlinable
    nonisolated public init(aspectRatio: CGFloat? = nil, contentMode: ContentMode) {
        self.aspectRatio = aspectRatio
        self.contentMode = contentMode
    }

    public static func _makeView(
        modifier: _GraphValue<_AspectRatioLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let shape = modifier.value
        return body(_Graph(), inputs).changing {
            $0.changed(
                size: { offer, item in item.size(shape.offer(offer, item)) },
                place: { whole, item in centered(item, shape.offer(whole.offer, item), in: whole.rectangle) })
        }
    }

    /// The largest size of this shape inside the room offered, or the smallest around it.
    private func offer(_ offered: ProposedViewSize, _ item: Item) -> ProposedViewSize {
        let ideal = item.size(.unspecified)
        guard let ratio = aspectRatio ?? (ideal.height > 0 ? ideal.width / ideal.height : nil), ratio > 0 else {
            return offered
        }
        switch (offered.width, offered.height) {
        case (nil, nil):
            return .unspecified
        case let (width?, nil): return ProposedViewSize(width: width, height: width / ratio)
        case let (nil, height?): return ProposedViewSize(width: height * ratio, height: height)
        case let (width?, height?):
            let isWider = height * ratio < width
            let isByHeight = contentMode == .fit ? isWider : !isWider
            if isByHeight { return ProposedViewSize(width: height * ratio, height: height) }
            return ProposedViewSize(width: width, height: width / ratio)
        }
    }
}

extension View {
    @inlinable
    nonisolated public func aspectRatio(_ aspectRatio: CGFloat? = nil, contentMode: ContentMode) -> some View {
        return modifier(_AspectRatioLayout(aspectRatio: aspectRatio, contentMode: contentMode))
    }
    @inlinable
    nonisolated public func aspectRatio(_ aspectRatio: CGSize, contentMode: ContentMode) -> some View {
        return self.aspectRatio(aspectRatio.width / aspectRatio.height, contentMode: contentMode)
    }
    @inlinable
    nonisolated public func scaledToFit() -> some View { return aspectRatio(contentMode: .fit) }
    @inlinable
    nonisolated public func scaledToFill() -> some View { return aspectRatio(contentMode: .fill) }
}

// MARK: What is shown with it

extension Item {
    /// The same part with another over or behind it, which is offered as much room as this one takes.
    func with(_ other: @escaping () -> Item, _ alignment: Alignment, isBehind: Bool) -> Item {
        return placed { [self] whole, look, host, place in
            let (count, offer) = (host.shownCount, ProposedViewSize(whole.rectangle.size))
            place(whole, look, host)
            let other = other()
            let own = ViewDimensions(size: whole.rectangle.size, guide: guide)
            let size = other.dimensions(offer)
            let corner = CGPoint(
                x: whole.rectangle.left + own[alignment.horizontal] - size[alignment.horizontal],
                y: whole.rectangle.top + own[alignment.vertical] - size[alignment.vertical])
            let places = Place(CGRect(origin: corner, size: size.size), offer)
            if isBehind {
                host.behind(count) { other.place(places, look, host) }
            } else {
                other.place(places, look, host)
            }
        }
    }
}

/// A view shown with each part of another. Those for parts beyond the first are made when they turn up.
final class SideViews<Content: View> {
    private let view: Content
    private let name: String
    private let inputs: _ViewInputs
    private var parts: [PartKey]

    init(_ view: Content, _ name: String, _ inputs: _ViewInputs) {
        (self.view, self.name) = (view, name)
        var inputs = inputs
        inputs.around = inputs.around.alone
        self.inputs = inputs
        parts = inputs.node.kept["\(name) parts"] as? [PartKey] ?? [PartKey(view: nil, number: 0)]
        for part in parts { make(view, Key(name: name, part: part), inputs) }
    }

    func items(_ part: PartKey) -> [Item] {
        let key = Key(name: name, part: part)
        if !parts.contains(part) {
            make(view, key, inputs)
            parts.append(part)
            inputs.node.kept["\(name) parts"] = parts
        }
        return inputs.node.outputsOfChild(key).items()
    }

    func preferences(_ key: ObjectIdentifier) -> [Any] {
        return parts.flatMap { inputs.node.outputsOfChild(Key(name: name, part: $0)).preferences(key) }
    }

    private struct Key: Hashable {
        let name: String
        let part: PartKey
    }
}

/// Shows `view` over or behind every part that `body` gives.
private func showing<Side: View>(
    _ view: Side, _ alignment: Alignment, isBehind: Bool, _ inputs: _ViewInputs,
    _ body: (_Graph, _ViewInputs) -> _ViewOutputs
) -> _ViewOutputs {
    let made = body(_Graph(), inputs)
    let sides = SideViews(view, "side", inputs)
    let both = made.changingEach { part, item in
        item.with({ layered(sides.items(part), .center) }, alignment, isBehind: isBehind)
    }
    return _ViewOutputs(entries: both.entries, preferences: { made.preferences($0) + sides.preferences($0) })
}

@frozen
nonisolated public struct _OverlayModifier<Overlay: View>: ViewModifier {
    public var overlay: Overlay
    public var alignment: Alignment
    public typealias Body = Never
    @inlinable
    nonisolated public init(overlay: Overlay, alignment: Alignment = .center) {
        self.overlay = overlay
        self.alignment = alignment
    }
    public static func _makeView(
        modifier: _GraphValue<_OverlayModifier<Overlay>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return showing(modifier.value.overlay, modifier.value.alignment, isBehind: false, inputs, body)
    }
}

@frozen
nonisolated public struct _BackgroundModifier<Background: View>: ViewModifier {
    public var background: Background
    public var alignment: Alignment
    public typealias Body = Never
    @inlinable
    nonisolated public init(background: Background, alignment: Alignment = .center) {
        self.background = background
        self.alignment = alignment
    }
    public static func _makeView(
        modifier: _GraphValue<_BackgroundModifier<Background>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return showing(modifier.value.background, modifier.value.alignment, isBehind: true, inputs, body)
    }
}

extension _OverlayModifier: Equatable where Overlay: Equatable {}
extension _BackgroundModifier: Equatable where Background: Equatable {}

extension View {
    @inlinable
    @_disfavoredOverload
    nonisolated public func overlay<Overlay: View>(_ overlay: Overlay, alignment: Alignment = .center) -> some View {
        return modifier(_OverlayModifier(overlay: overlay, alignment: alignment))
    }
    nonisolated public func overlay<Shown: View>(
        alignment: Alignment = .center, @ViewBuilder content: () -> Shown
    ) -> some View { return modifier(_OverlayModifier(overlay: content(), alignment: alignment)) }
    @inlinable
    @_disfavoredOverload
    nonisolated public func background<Background: View>(
        _ background: Background, alignment: Alignment = .center
    ) -> some View { return modifier(_BackgroundModifier(background: background, alignment: alignment)) }
    nonisolated public func background<Shown: View>(
        alignment: Alignment = .center, @ViewBuilder content: () -> Shown
    ) -> some View { return modifier(_BackgroundModifier(background: content(), alignment: alignment)) }
}
