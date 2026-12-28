// The values SwiftUI's protocols hand around, which programs only pass on.
//
// Used by every other file here, and by name in each program's own views. Uses `Node` from
// `nodes.swift`: what is an attribute graph on an iPhone is a tree of nodes here.
//
// Main parts, in order: a value's place in the tree, what a view is made from and gives, the
// same for scenes and properties, and the names of parts we never call.

import AttributeGraph
import CoreGraphics

/// A value on its way into a node.
public struct _GraphValue<Value>: Equatable {
    var value: Value

    init(_ value: Value) { self.value = value }

    /// For the kits beside SwiftUI that make content of their own from a graph value.
    @_spi(Kits) public var kitValue: Value { return value }

    public subscript<Part>(keyPath: KeyPath<Value, Part>) -> _GraphValue<Part> {
        return _GraphValue<Part>(value[keyPath: keyPath])
    }

    public subscript<Part>(offset project: (inout Value) -> PointerOffset<Value, Part>) -> _GraphValue<Part> {
        var root = value
        let offset = project(&root)
        return _GraphValue<Part>(offset.read(from: &root))
    }

    public static func == (first: _GraphValue<Value>, second: _GraphValue<Value>) -> Bool {
        return isSame(first.value, second.value)
    }
}

public struct _Graph {}

/// What the views above mean to those below, besides settings. It stays the same for a view's whole life.
struct Surroundings {
    /// What the views above do to each change, as `.animation` and `.transaction` ask.
    var changes: [(inout Transaction) -> Void] = []
    /// Which way the stack around a view runs.
    var axis: Axis?
    /// Places with a name, to tell others from.
    var spaces: [AnyHashable: Spot] = [:]
    /// Whether it is one of the views that a stack or the like holds, and not alone in its place.
    var isListed = false
    /// Whether whoever holds the views wants each made only once it comes on the screen.
    var isLazy = false
    /// The node, by its number, that gathers the views for a program.
    var gatherer: Int?
    /// What was done to the settings since the views began to be gathered that a program will put elsewhere.
    var settingChanges: [(inout EnvironmentValues) -> Void]?
    /// What programs say of the next section inside.
    var sectionValues: [SectionValues] = []
    var preferenceTypes: PreferenceTypes?
    /// The scrolled view around, if there is one.
    var scrolled: ScrolledArea?
    /// Those above that want to know which scrolled views there are below.
    var scrollFinders: [ScrollFinder] = []
    /// What the first scrolled view below is to tell.
    var scrollWatchers: [ScrollWatcher] = []
    /// Whether the scrolled view may come to rest at each view of the next stack.
    var isMarkingTargets = false

    /// The same for a view that is alone in its place, as over or behind another one.
    var alone: Surroundings {
        var alone = self
        (alone.isListed, alone.isLazy) = (false, false)
        return alone
    }
}

/// What a view or a modifier is made from: its own node, and what it gets from above.
public struct _ViewInputs {
    let node: Node
    var environment: EnvironmentValues
    var around = Surroundings()

    /// The change now carried out, as the views above let it through.
    var transaction: Transaction {
        var transaction = node.updates.transaction
        around.changes.forEach { $0(&transaction) }
        return transaction
    }

    /// The same for a node below.
    func at(_ node: Node) -> _ViewInputs { return _ViewInputs(node: node, environment: environment, around: around) }
}

/// What a view shows. The node gives it anew for each layout, as parts below may have changed.
public struct _ViewOutputs {
    /// Its parts, and the views that are only made when somebody looks for them.
    let entries: () -> [ListEntry]
    /// What the views below say about themselves for one key, each a `Kept` value, in order.
    let preferences: (ObjectIdentifier) -> [Any]

    init(entries: @escaping () -> [ListEntry], preferences: @escaping (ObjectIdentifier) -> [Any]) {
        self.entries = entries
        self.preferences = preferences
    }

    init(items: @escaping () -> [Item], preferences: @escaping (ObjectIdentifier) -> [Any] = { _ in [] }) {
        self.init(entries: { items().map { .part($0) } }, preferences: preferences)
    }

    /// All parts, for which every view is made.
    func items() -> [Item] { return entries().flatMap { $0.items() } }

    static let none = _ViewOutputs(items: { [] })

    /// Several made views, one after another.
    static func joined(_ outputs: [_ViewOutputs]) -> _ViewOutputs {
        return _ViewOutputs(
            entries: { outputs.flatMap { $0.entries() } },
            preferences: { key in outputs.flatMap { $0.preferences(key) } })
    }

    /// The same with each item changed.
    func changing(_ change: @escaping (Item) -> Item) -> _ViewOutputs {
        return changingEach { _, item in change(item) }
    }

    /// The same, with something that stays the same for each item to know it by.
    func changingEach(_ change: @escaping (PartKey, Item) -> Item) -> _ViewOutputs {
        return _ViewOutputs(entries: { entries().changing(change) }, preferences: preferences)
    }

    /// The same with all items made into others.
    func gathering(_ gather: @escaping ([Item]) -> [Item]) -> _ViewOutputs {
        return _ViewOutputs(items: { gather(items()) }, preferences: preferences)
    }
}

/// The same two for a view that may be a list of several; ours always may.
public struct _ViewListInputs {
    var inputs: _ViewInputs
}
public struct _ViewListOutputs {
    let made: _ViewOutputs
}
public struct _ViewListCountInputs {}

public struct _GraphInputs {
    var environment: EnvironmentValues
    /// The modifier's own place, for those that keep something from one time to the next.
    var node: Node?
}

public struct _DynamicPropertyBuffer {}

public struct _SceneInputs {
    let node: Node
    var environment: EnvironmentValues
}

public struct _SceneOutputs {}

/// How a view is asked for its size; programs may only pass it on.
public struct _ProposedSize {
    let proposal: ProposedViewSize
}

public struct _LayoutTraits: Equatable {}

public struct _PlatformViewRepresentableLayoutOptions: OptionSet {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
}

public struct _IdentifiedViewProxy {
    public var identifier: AnyHashable
    var bounds: () -> CGRect = { .zero }
    public var boundingRect: CGRect { return bounds() }
}

public enum _IdentifiedViewTree {
    case empty
    case proxy(_IdentifiedViewProxy)
    case array([_IdentifiedViewTree])

    public func forEach(_ body: (_IdentifiedViewProxy) -> Void) {
        switch self {
        case .empty: break
        case let .proxy(proxy): body(proxy)
        case let .array(trees): trees.forEach { $0.forEach(body) }
        }
    }
}
