// Where a scrolled view is, for programs that say so or want to know: by name, by edge or by numbers.
//
// Used by programs through `ScrollViewReader` and `scrollPosition`. Uses `ScrollFinder` and `ScrollWatcher` to get to
// the scrolled views below.
//
// Main parts, in order: `ScrollViewReader`, `ScrollPosition`, and `KeptPosition`, which keeps a program's value and
// the scrolled view together.

import CoreGraphics

public struct ScrollViewProxy {
    fileprivate let finder: ScrollFinder

    public func scrollTo<ID: Hashable>(_ id: ID, anchor: UnitPoint? = nil) {
        finder.scroll(to: ScrollGoal(place: .view(AnyHashable(id), anchor), transaction: .now))
    }
}

@frozen
nonisolated public struct ScrollViewReader<Content: View>: View {
    public var content: (ScrollViewProxy) -> Content
    @inlinable
    nonisolated public init(@ViewBuilder content: @escaping (ScrollViewProxy) -> Content) { self.content = content }
    nonisolated public var body: some View { ReaderContent(content: content) }
}

private struct ReaderContent<Content: View>: View {
    let content: (ScrollViewProxy) -> Content
    typealias Body = Never
    nonisolated static func _makeView(
        view: _GraphValue<ReaderContent<Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let node = inputs.node
        let finder = node.kept["finder"] as? ScrollFinder ?? ScrollFinder()
        node.kept["finder"] = finder
        var inside = inputs
        inside.around.scrollFinders.append(finder)
        let content = view.value.content
        return listed(node.reading { content(ScrollViewProxy(finder: finder)) }, 0, inside)
    }
}

// MARK: The position

public struct ScrollPosition: Sendable {
    fileprivate enum Place {
        case nowhere
        case view(any Hashable & Sendable, UnitPoint?)
        case edge(Edge)
        case point(x: CGFloat?, y: CGFloat?)
    }
    fileprivate var place = Place.nowhere
    fileprivate let kind: any (Hashable & Sendable).Type
    /// Counts up each time a program names a place, so that it goes there again even if it is the same.
    fileprivate var asked = 0
    /// Whether a finger moved it since a program last said where it is to be.
    public internal(set) var isPositionedByUser = false

    private static func kind<ID: Hashable & Sendable>(_ type: ID.Type) -> any (Hashable & Sendable).Type { return type }

    public init(idType: (some Hashable & Sendable).Type = Never.self) { kind = ScrollPosition.kind(idType) }
    public init(id: some Hashable & Sendable, anchor: UnitPoint? = nil) {
        kind = ScrollPosition.kind(type(of: id))
        scrollTo(id: id, anchor: anchor)
    }
    public init(idType: (some Hashable & Sendable).Type = Never.self, edge: Edge) {
        self.init(idType: idType)
        scrollTo(edge: edge)
    }
    public init(idType: (some Hashable & Sendable).Type = Never.self, point: CGPoint) {
        self.init(idType: idType)
        scrollTo(point: point)
    }
    public init(idType: (some Hashable & Sendable).Type = Never.self, x: CGFloat, y: CGFloat) {
        self.init(idType: idType, point: CGPoint(x: x, y: y))
    }
    public init(idType: (some Hashable & Sendable).Type = Never.self, x: CGFloat) {
        self.init(idType: idType)
        scrollTo(x: x)
    }
    public init(idType: (some Hashable & Sendable).Type = Never.self, y: CGFloat) {
        self.init(idType: idType)
        scrollTo(y: y)
    }

    private mutating func go(to place: Place) {
        (self.place, isPositionedByUser) = (place, false)
        asked += 1
    }
    public mutating func scrollTo(id: some Hashable & Sendable, anchor: UnitPoint? = nil) { go(to: .view(id, anchor)) }
    public mutating func scrollTo(edge: Edge) { go(to: .edge(edge)) }
    public mutating func scrollTo(point: CGPoint) { go(to: .point(x: point.x, y: point.y)) }
    public mutating func scrollTo(x: CGFloat, y: CGFloat) { go(to: .point(x: x, y: y)) }
    public mutating func scrollTo(x: CGFloat) { go(to: .point(x: x, y: nil)) }
    public mutating func scrollTo(y: CGFloat) { go(to: .point(x: nil, y: y)) }

    public var edge: Edge? {
        if case let .edge(edge) = place { return edge }
        return nil
    }
    public var x: CGFloat? {
        if case let .point(x, _) = place { return x }
        return nil
    }
    public var y: CGFloat? {
        if case let .point(_, y) = place { return y }
        return nil
    }
    public var point: CGPoint? {
        guard let x, let y else { return nil }
        return CGPoint(x: x, y: y)
    }
    public var viewID: (any Hashable & Sendable)? {
        if case let .view(id, _) = place { return id }
        return nil
    }
    public func viewID<ID: Hashable & Sendable>(type: ID.Type) -> ID? { return viewID as? ID }

    /// For the kits beside SwiftUI whose own views scroll: a finger moved it.
    @_spi(Kits) public mutating func kitNoteMoved() { note([]) }

    fileprivate var name: AnyHashable? { return viewID.map { AnyHashable($0) } }

    /// Notes what a finger moved it to: the view that is there, if it has a name of the right type.
    fileprivate mutating func note(_ names: [AnyHashable]) {
        isPositionedByUser = true
        place = .nowhere
        for name in names {
            if let known = name.base as? any Hashable, type(of: known) == kind {
                // The program's own type said that it may cross threads; the two kinds of value look the same.
                place = .view(unsafeBitCast(known, to: (any Hashable & Sendable).self), nil)
                return
            }
        }
    }
}

extension ScrollPosition: Equatable {
    public static func == (first: ScrollPosition, second: ScrollPosition) -> Bool {
        return first.isPositionedByUser == second.isPositionedByUser && first.asked == second.asked
            && first.name == second.name && first.edge == second.edge && first.x == second.x && first.y == second.y
    }
}

// MARK: Keeping it

/// A program's own value for where a scrolled view is.
final class KeptPosition {
    /// Where to go, if the program said so since the last time.
    private var wanted: ScrollGoal?
    /// The view to stay with while others around it come and go, and where it was seen.
    private var stay: (name: AnyHashable, anchor: UnitPoint?)?
    private var lastPlace: CGPoint?
    var anchor: UnitPoint?
    /// Tells the program which views are there now.
    var tell: ([AnyHashable]) -> Void = { _ in }
    private var told: [AnyHashable] = []

    func go(to place: ScrollGoal.Place, _ transaction: Transaction) {
        var place = place
        if case let .view(name, _) = place, let own = transaction.scrollTargetAnchor { place = .view(name, own) }
        wanted = ScrollGoal(place: place, transaction: transaction)
        stay = nil
        if case let .view(name, anchor) = place { stay = (name, anchor) }
        (lastPlace, told) = (nil, [])
    }

    func forget() { (wanted, stay, lastPlace) = (nil, nil, nil) }

    /// Called at the end of each layout of the scrolled view.
    func look(_ area: ScrolledArea, isByUser: Bool) {
        if let wanted {
            self.wanted = nil
            return area.scroll(to: wanted)
        }
        if isByUser {
            let names = nearest(area)
            if let name = names.first { (stay, lastPlace) = ((name, anchor), area.place(of: name)?.origin) }
            guard names != told else { return }
            told = names
            return tell(names)
        }
        guard let stay, let place = area.place(of: stay.name)?.origin else { return }
        if let lastPlace, lastPlace != place {
            area.adjust(.vertical, place.y - lastPlace.y)
            area.adjust(.horizontal, place.x - lastPlace.x)
        }
        lastPlace = place
    }

    /// The names of the view that is at the anchor, or else of the first that is seen.
    private func nearest(_ area: ScrolledArea) -> [AnyHashable] {
        let (seen, targets) = (area.visible, area.targets)
        guard let anchor else {
            let first = targets.first { target in
                Axis.allCases.allSatisfy {
                    !area.scrolls($0) || target.place.origin[$0] + target.place.size[$0] > seen.origin[$0] + 0.5
                }
            }
            return first?.name ?? []
        }
        let point = CGPoint(x: seen.left + seen.size.width * anchor.x, y: seen.top + seen.size.height * anchor.y)
        func distance(_ place: CGRect) -> CGFloat {
            return Axis.allCases.filter { area.scrolls($0) }.map { axis in
                max(place.origin[axis] - point[axis], point[axis] - place.origin[axis] - place.size[axis], 0)
            }.reduce(0, +)
        }
        return targets.min { distance($0.place) < distance($1.place) }?.name ?? []
    }
}

/// Has the first scrolled view inside tell `watcher` what it wants to know.
func watchingScroll(
    _ inputs: _ViewInputs, _ body: (_Graph, _ViewInputs) -> _ViewOutputs, _ set: (ScrollWatcher) -> Void
) -> _ViewOutputs {
    let watcher = inputs.node.kept["watcher"] as? ScrollWatcher ?? ScrollWatcher()
    inputs.node.kept["watcher"] = watcher
    set(watcher)
    var inside = inputs
    inside.around.scrollWatchers.append(watcher)
    return body(_Graph(), inside)
}

private struct PositionModifier: ViewModifier {
    let position: Binding<ScrollPosition>
    let anchor: UnitPoint?
    typealias Body = Never
    nonisolated init(_ position: Binding<ScrollPosition>, _ anchor: UnitPoint?) {
        (self.position, self.anchor) = (position, anchor)
    }
    nonisolated static func _makeView(
        modifier: _GraphValue<PositionModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (position, anchor, node) = (modifier.value.position, modifier.value.anchor, inputs.node)
        let value = node.reading { position.wrappedValue }
        return watchingScroll(inputs, body) { watcher in
            let kept = watcher.position ?? KeptPosition()
            watcher.position = kept
            kept.anchor = anchor
            kept.tell = { names in
                node.updates.afterwards(.changed) {
                    var now = position.wrappedValue
                    now.note(names)
                    if now != position.wrappedValue { position.wrappedValue = now }
                }
            }
            guard node.kept["asked"] as? Int != value.asked else { return }
            node.kept["asked"] = value.asked
            switch value.place {
            case .nowhere: kept.forget()
            case let .view(id, own): kept.go(to: .view(AnyHashable(id), own ?? anchor), inputs.transaction)
            case let .edge(edge): kept.go(to: .edge(edge), inputs.transaction)
            case let .point(x, y): kept.go(to: .point(x: x, y: y), inputs.transaction)
            }
        }
    }
}

private struct NamedPositionModifier<ID: Hashable>: ViewModifier {
    let id: Binding<ID?>
    let anchor: UnitPoint?
    typealias Body = Never
    nonisolated init(_ id: Binding<ID?>, _ anchor: UnitPoint?) { (self.id, self.anchor) = (id, anchor) }
    nonisolated static func _makeView(
        modifier: _GraphValue<NamedPositionModifier<ID>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (id, anchor, node) = (modifier.value.id, modifier.value.anchor, inputs.node)
        let value = node.reading { id.wrappedValue }
        return watchingScroll(inputs, body) { watcher in
            let kept = watcher.position ?? KeptPosition()
            watcher.position = kept
            kept.anchor = anchor
            kept.tell = { names in
                guard let name = names.lazy.compactMap({ $0.base as? ID }).first else { return }
                // What the finger did isn't a place to go to again.
                node.kept["id"] = Kept<ID?>(value: name)
                node.updates.afterwards(.changed) { if id.wrappedValue != name { id.wrappedValue = name } }
            }
            let last = node.kept["id"] as? Kept<ID?>
            node.kept["id"] = Kept(value: value)
            guard last == nil || last?.value != value else { return }
            if let value { kept.go(to: .view(AnyHashable(value), anchor), inputs.transaction) } else { kept.forget() }
        }
    }
}

extension View {
    nonisolated public func scrollPosition(
        _ position: Binding<ScrollPosition>, anchor: UnitPoint? = nil
    ) -> some View { return modifier(PositionModifier(position, anchor)) }
    nonisolated public func scrollPosition(
        id: Binding<(some Hashable)?>, anchor: UnitPoint? = nil
    ) -> some View { return modifier(NamedPositionModifier(id, anchor)) }
}
