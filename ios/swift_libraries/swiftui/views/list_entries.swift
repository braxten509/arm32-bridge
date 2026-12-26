// What a view that holds several gives: its parts, and the views that are only made when they are looked for.
//
// Used by every view and modifier through `_ViewOutputs`, and by lazy stacks and lists, which look at one entry
// after another. Uses `Node` to make a view later.
//
// Main parts, in order: `PartKey`, `LaterView`, `ListEntry`, and `listed`, which makes a view now or later.

/// What a part of a list of views is known by, however many others there are around it.
struct PartKey: Hashable {
    /// The view that is made later and that it belongs to, if it does.
    let view: LaterKey?
    let number: Int
}

struct LaterKey: Hashable {
    let holder: Int
    let key: AnyHashable
}

/// A view that is only made once somebody opens it.
struct LaterView {
    let key: LaterKey
    /// What a list of data calls it.
    let identity: AnyHashable?
    var section: SectionPlace?
    /// What the views between the list and this one do to the settings.
    let settingChanges: [(inout EnvironmentValues) -> Void]
    /// Its node, once it is made.
    let node: () -> Node?
    /// Makes it, unless that is done, and gives what it holds.
    let open: () -> [ListEntry]

    /// Makes it off the screen, unless it is there already.
    func openedOut() -> [ListEntry] {
        Node.isNextOut = node() == nil
        defer { Node.isNextOut = false }
        return open()
    }

    /// The same with what it holds changed.
    func opening(_ change: @escaping ([ListEntry]) -> [ListEntry]) -> LaterView {
        return LaterView(
            key: key, identity: identity, section: section, settingChanges: settingChanges, node: node,
            open: { change(open()) })
    }
}

enum ListEntry {
    case part(Item)
    case later(LaterView)

    func items() -> [Item] {
        switch self {
        case let .part(item): return [item]
        case let .later(view): return view.open().flatMap { $0.items() }
        }
    }
}

extension Array where Element == ListEntry {
    /// The same with each item changed, now or when its view is made.
    func changing(_ change: @escaping (PartKey, Item) -> Item, in view: LaterKey? = nil) -> [ListEntry] {
        return enumerated().map { number, entry in
            switch entry {
            case let .part(item): return .part(change(PartKey(view: view, number: number), item))
            case let .later(later):
                return .later(
                    later.opening { $0.changing(change, in: later.key) })
            }
        }
    }

    /// The same as parts of a section.
    func placed(in section: SectionPlace) -> [ListEntry] {
        return map { entry in
            switch entry {
            case var .part(item):
                item.section = section
                return .part(item)
            case let .later(later):
                var placed = later.opening { $0.placed(in: section) }
                placed.section = section
                return .later(placed)
            }
        }
    }

    /// The items of all views that are made.
    func known(in view: LaterKey? = nil) -> [(key: PartKey, item: Item)] {
        return enumerated().flatMap { number, entry -> [(key: PartKey, item: Item)] in
            switch entry {
            case let .part(item): return [(PartKey(view: view, number: number), item)]
            case let .later(later): return later.node() == nil ? [] : later.open().known(in: later.key)
            }
        }
    }
}

/// A view that only holds others, each of which a list then has as its own.
protocol ListShaped {
    static var isList: Bool { get }
}

func isList(_ type: Any.Type) -> Bool { return (type as? any ListShaped.Type)?.isList ?? false }

/// Makes `view` for a list at place `key`: at once, or when somebody looks for it if the list is a lazy one.
func listed<Content: View>(
    _ view: Content, _ key: AnyHashable, _ inputs: _ViewInputs, _ identity: AnyHashable? = nil,
    isList: Bool = isList(Content.self)
) -> _ViewOutputs {
    return listed(key, inputs, identity, isList: isList) { make(view, key, $0) }
}

/// The same for a view whose value is only found out when it is made.
func listed(
    _ key: AnyHashable, _ inputs: _ViewInputs, _ identity: AnyHashable?, isList: Bool,
    _ makeView: @escaping (_ViewInputs) -> _ViewOutputs
) -> _ViewOutputs {
    guard inputs.around.isLazy, !isList else { return makeView(inputs) }
    let node = inputs.node
    if node.child(at: key) != nil { _ = makeView(inputs) } else { node.keep(key) }
    let view = LaterView(
        key: LaterKey(holder: node.number, key: key), identity: identity,
        settingChanges: inputs.around.settingChanges ?? [],
        node: { [weak node] in node?.child(at: key) },
        open: { [weak node] in
            guard let node, !node.isGone else { return [] }
            if node.child(at: key) == nil {
                // Settings may have changed since, without a reason to make the holder again.
                var inputs = inputs
                inputs.environment = node.environment
                _ = makeView(inputs)
            }
            return node.outputsOfChild(key).entries()
        })
    return _ViewOutputs(
        entries: { [.later(view)] }, preferences: { [weak node] in node?.outputsOfChild(key).preferences($0) ?? [] })
}
