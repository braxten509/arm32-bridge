// How big a view is and where it lies, for views that are made from that.
//
// Used by programs through `GeometryReader` and `onGeometryChange`. Uses `Spot`, which each layout tells
// where a view lies.
//
// Main parts, in order: coordinate spaces, `GeometryProxy`, `GeometryReader`, and being told of changes.

import CoreGraphics

public enum CoordinateSpace: Hashable {
    case global
    case local
    case named(AnyHashable)

    public var isGlobal: Bool { return self == .global }
    public var isLocal: Bool { return self == .local }
}

public protocol CoordinateSpaceProtocol {
    var coordinateSpace: CoordinateSpace { get }
}

public struct NamedCoordinateSpace: CoordinateSpaceProtocol, Equatable {
    fileprivate let name: AnyHashable
    init(_ name: AnyHashable) { self.name = name }
    public var coordinateSpace: CoordinateSpace { return .named(name) }
}

public struct LocalCoordinateSpace: CoordinateSpaceProtocol {
    public init() {}
    public var coordinateSpace: CoordinateSpace { return .local }
}

public struct GlobalCoordinateSpace: CoordinateSpaceProtocol {
    public init() {}
    public var coordinateSpace: CoordinateSpace { return .global }
}

/// What the scrolled views around a view are called.
struct ScrollSpaceName: Hashable { let axis: Axis? }

extension CoordinateSpaceProtocol where Self == NamedCoordinateSpace {
    public static func named(_ name: some Hashable) -> NamedCoordinateSpace { return .init(AnyHashable(name)) }
    public static func scrollView(axis: Axis) -> Self { return .init(ScrollSpaceName(axis: axis)) }
    public static var scrollView: NamedCoordinateSpace { return .init(ScrollSpaceName(axis: nil)) }
}

extension CoordinateSpaceProtocol where Self == LocalCoordinateSpace {
    public static var local: LocalCoordinateSpace { return .init() }
}

extension CoordinateSpaceProtocol where Self == GlobalCoordinateSpace {
    public static var global: GlobalCoordinateSpace { return .init() }
}

@frozen
nonisolated public struct _CoordinateSpaceModifier<Name: Hashable>: ViewModifier, Equatable {
    public var name: Name
    public typealias Body = Never
    @inlinable
    nonisolated public init(name: Name) { self.name = name }

    public static func _makeViewInputs(
        modifier: _GraphValue<_CoordinateSpaceModifier<Name>>, inputs: inout _ViewInputs
    ) {}

    public static func _makeView(
        modifier: _GraphValue<_CoordinateSpaceModifier<Name>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let spot = spot(of: inputs)
        var inside = inputs
        inside.around.spaces[(modifier.value.name as? AnyHashable) ?? AnyHashable(modifier.value.name)] = spot
        return spotted(body(_Graph(), inside), inputs).outputs
    }
}

extension View {
    @inlinable
    nonisolated public func coordinateSpace<Name: Hashable>(name: Name) -> some View {
        return modifier(_CoordinateSpaceModifier(name: name))
    }
    nonisolated public func coordinateSpace(_ name: NamedCoordinateSpace) -> some View {
        return modifier(_CoordinateSpaceModifier(name: name.name))
    }
}

/// The place where the view of `inputs` lies, which its layouts note.
func spot(of inputs: _ViewInputs) -> Spot {
    let spot = inputs.node.kept["spot"] as? Spot ?? Spot(inputs.around.spaces)
    inputs.node.kept["spot"] = spot
    spot.container = inputs.environment.drawingContainer
    spot.margins = { [scrolled = inputs.around.scrolled] in containerMargins(scrolled) }
    return spot
}

/// `outputs` as one part whose place is noted.
func spotted(_ outputs: _ViewOutputs, _ inputs: _ViewInputs) -> (outputs: _ViewOutputs, spot: Spot) {
    let spot = spot(of: inputs)
    let noted = outputs.gathering { items in
        [
            layered(items, .center).placed { whole, look, host, place in
                spot.note(whole.rectangle, look, host)
                place(whole, look, host)
            }
        ]
    }
    return (noted, spot)
}

/// The room a view was given, and where that is.
public struct GeometryProxy {
    let spot: Spot

    public var size: CGSize { return spot.rectangle.size }
    public var safeAreaInsets: EdgeInsets { return spot.safeAreaInsets }

    public subscript<Value>(anchor: Anchor<Value>) -> Value {
        spot.isWatched = true
        return anchor.value(from: spot)
    }

    @_disfavoredOverload
    public func frame(in coordinateSpace: CoordinateSpace) -> CGRect {
        guard coordinateSpace != .local else { return CGRect(origin: .zero, size: size) }
        spot.isWatched = true
        let onScreen = spot.onScreen(CGRect(origin: .zero, size: size))
        guard case let .named(name) = coordinateSpace, let space = spot.spaces[name] else { return onScreen }
        return space.inside(onScreen)
    }
    public func frame(in coordinateSpace: some CoordinateSpaceProtocol) -> CGRect {
        return frame(in: coordinateSpace.coordinateSpace)
    }

    /// How far the corners of the window's own controls reach in; a phone has none.
    public var containerCornerInsets: RectangleCornerInsets { return RectangleCornerInsets() }

    /// The round corners that run along those of the container around it.
    public var concentricCornerRadii: RectangleCornerRadii? {
        return concentricCornerRadii(in: CGRect(origin: .zero, size: size))
    }
    public func concentricCornerRadii(in frame: CGRect) -> RectangleCornerRadii? {
        guard let container = spot.container, let corners = container.corners(container.spot.rectangle.size) else {
            return nil
        }
        spot.isWatched = true
        let around = container.spot.rectangle.size
        let place = container.spot.inside(spot.onScreen(frame))
        func radius(_ corner: Edge.Corner.Style, _ across: CGFloat, _ down: CGFloat) -> CGFloat {
            return max(0, corner.radius - max(0, min(across, down)))
        }
        let (right, bottom) = (around.width - place.right, around.height - place.bottom)
        return RectangleCornerRadii(
            topLeading: radius(corners.topLeading, place.left, place.top),
            bottomLeading: radius(corners.bottomLeading, place.left, bottom),
            bottomTrailing: radius(corners.bottomTrailing, right, bottom),
            topTrailing: radius(corners.topTrailing, right, place.top))
    }

    /// Parts of the screen that the device keeps for itself, as beside a fold; these phones have none.
    public func reservedRegions(
        kind: ReservedRegion.Kind, options: ReservedRegion.QueryOptions = [],
        layoutDirectionBehavior: LayoutDirectionBehavior = .mirrors
    ) -> [ReservedRegion] { return [] }

    /// How far the view has to keep from its edges to lie within the margins of what `guide` names.
    public func contentMargins(for guide: ContentMarginGuide, edges: Edge.Set = .all) -> EdgeInsets {
        return (spot.margins?() ?? EdgeInsets()).only(edges)
    }

    /// The room of the named view around this one, as this one sees it.
    public func bounds(of coordinateSpace: NamedCoordinateSpace) -> CGRect? {
        spot.isWatched = true
        guard let space = spot.spaces[coordinateSpace.name] else { return nil }
        return spot.inside(space.onScreen(space.visible))
    }
}

@frozen
nonisolated public struct GeometryReader<Content: View>: View {
    public var content: (GeometryProxy) -> Content
    public typealias Body = Never
    @inlinable
    nonisolated public init(@ViewBuilder content: @escaping (GeometryProxy) -> Content) { self.content = content }

    /// The content is made when the room is known, and again whenever that changes.
    public static func _makeView(view: _GraphValue<GeometryReader<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        let (node, content, spot) = (inputs.node, view.value.content, spot(of: inputs))
        var inputs = inputs
        inputs.around = inputs.around.alone
        var last: (size: CGSize, onScreen: CGRect)?
        node.keep(0)
        let item = Item(size: { $0.replacingUnspecifiedDimensions() }) { [unowned node] whole, look, host in
            let rectangle = whole.rectangle
            spot.note(rectangle, look, host)
            let onScreen = spot.onScreen(CGRect(origin: .zero, size: rectangle.size))
            let isSamePlace = !spot.isWatched || last?.onScreen == onScreen
            if last?.size != rectangle.size || !isSamePlace {
                last = (rectangle.size, onScreen)
                spot.isWatched = false
                make(node.reading { content(GeometryProxy(spot: spot)) }, 0, inputs)
            }
            node.outputsOfChild(0).items().forEach { $0.placedAtTop(whole, look, host) }
        }
        // What it saw of other places may only be known at the end of the layout.
        node.updates.watch(node) { [unowned node] in
            guard spot.isWatched, let known = last?.onScreen else { return }
            if spot.onScreen(CGRect(origin: .zero, size: known.size)) != known { node.updates.arrangeAgain() }
        }
        return _ViewOutputs(
            items: { [item] }, preferences: { [unowned node] in node.outputsOfChild(0).preferences($0) })
    }
}

extension Item {
    /// Shows it at the top leading corner of `rectangle`, in the size it takes there.
    fileprivate func placedAtTop(_ whole: Place, _ look: Look, _ host: PartsView) {
        let offer = ProposedViewSize(whole.rectangle.size)
        place(Place(CGRect(origin: whole.rectangle.origin, size: size(offer)), offer), look, host)
    }
}

@frozen
@preconcurrency
nonisolated public struct _GeometryActionModifier<Value: Equatable & Sendable>: ViewModifier {
    @preconcurrency public var value: @Sendable (GeometryProxy) -> Value
    public var action: (Value) -> Void
    public typealias Body = Never
    @preconcurrency
    @inlinable
    nonisolated public init(value: @escaping @Sendable (GeometryProxy) -> Value, action: @escaping (Value) -> Void) {
        self.value = value
        self.action = action
    }

    public static func _makeView(
        modifier: _GraphValue<_GeometryActionModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let action = modifier.value[keyPath: \.action]
        return watched(inputs, body, modifier.value[keyPath: \.value]) { action($1) }
    }

    public func value(geometry: GeometryProxy) -> Value { return value(geometry) }
    public func action(oldValue: Value, newValue: Value) { action(newValue) }
}

@frozen
@preconcurrency
nonisolated public struct _GeometryActionModifier2<Value: Equatable & Sendable>: ViewModifier {
    @usableFromInline
    internal var _value: @Sendable (GeometryProxy) -> Value
    nonisolated public var value: @Sendable (GeometryProxy) -> Value {
        get { return _value }
        set { _value = newValue }
    }
    public var action: (Value, Value) -> Void
    public typealias Body = Never
    @preconcurrency
    @inlinable
    nonisolated public init(
        value: @escaping @Sendable (GeometryProxy) -> Value, action: @escaping (Value, Value) -> Void
    ) {
        _value = value
        self.action = action
    }

    public static func _makeView(
        modifier: _GraphValue<_GeometryActionModifier2<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return watched(inputs, body, modifier.value[keyPath: \.value], modifier.value[keyPath: \.action])
    }

    public func value(geometry: GeometryProxy) -> Value { return value(geometry) }
    public func action(oldValue: Value, newValue: Value) { action(oldValue, newValue) }
}

/// Lets the size and place of what is inside change as one, which our layout does anyway.
@frozen
public struct _GeometryGroupEffect: Equatable, ViewModifier, Animatable, Sendable {
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Body = Never
    @inlinable
    nonisolated public init() {}

    nonisolated public static func _makeView(
        modifier: _GraphValue<_GeometryGroupEffect>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return body(_Graph(), inputs) }
}

extension View {
    @export(implementation)
    nonisolated public func geometryGroup() -> some View { return modifier(_GeometryGroupEffect()) }
}

/// Tells `action` whenever `value` of the place that `body` has changes, and once at first.
private func watched<Value: Equatable>(
    _ inputs: _ViewInputs, _ body: (_Graph, _ViewInputs) -> _ViewOutputs, _ value: @escaping (GeometryProxy) -> Value,
    _ action: @escaping (Value, Value) -> Void
) -> _ViewOutputs {
    let node = inputs.node
    let (outputs, spot) = spotted(body(_Graph(), inputs), inputs)
    node.updates.watch(node) { [unowned node] in
        guard spot.isKnown else { return }
        let now = value(GeometryProxy(spot: spot))
        let last = (node.kept["geometry"] as? Kept<Value>)?.value
        guard last != now else { return }
        node.kept["geometry"] = Kept(value: now)
        node.updates.afterwards(.changed) { action(last ?? now, now) }
    }
    return outputs
}

/// The newer way to be told, with the old value too.
private struct GeometryChangeModifier<Value: Equatable>: ViewModifier {
    let value: (GeometryProxy) -> Value
    let action: (Value, Value) -> Void
    typealias Body = Never
    nonisolated init(_ value: @escaping (GeometryProxy) -> Value, _ action: @escaping (Value, Value) -> Void) {
        (self.value, self.action) = (value, action)
    }
    nonisolated static func _makeView(
        modifier: _GraphValue<GeometryChangeModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return watched(inputs, body, modifier.value.value, modifier.value.action) }
}

extension View {
    @export(implementation)
    @preconcurrency
    nonisolated public func onGeometryChange<Value: Equatable & Sendable>(
        for type: Value.Type, of transform: @escaping @Sendable (GeometryProxy) -> Value,
        action: @escaping (_ newValue: Value) -> Void
    ) -> some View { return modifier(_GeometryActionModifier<Value>(value: transform, action: action)) }
    @preconcurrency
    nonisolated public func onGeometryChange<Value: Equatable & Sendable>(
        for type: Value.Type, of transform: @escaping @Sendable (GeometryProxy) -> Value,
        action: @escaping (_ oldValue: Value, _ newValue: Value) -> Void
    ) -> some View { return modifier(GeometryChangeModifier(transform, action)) }
}
