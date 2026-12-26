// The values SwiftUI's protocols hand around, which programs only pass on.
//
// Used by every other file here, and by name in each program's own views. Uses `Node` from
// `nodes.swift`: what is an attribute graph on an iPhone is a tree of nodes here.
//
// Main parts, in order: a value's place in the tree, what a view is made from and gives, the
// same for scenes and properties, and the names of parts we never call.

import CoreGraphics

/// A value on its way into a node.
public struct _GraphValue<Value>: Equatable {
    var value: Value

    init(_ value: Value) { self.value = value }

    public subscript<Part>(keyPath: KeyPath<Value, Part>) -> _GraphValue<Part> {
        return _GraphValue<Part>(value[keyPath: keyPath])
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
    let items: () -> [Item]
    /// What the views below say about themselves for one key, each a `Kept` value, in order.
    let preferences: (ObjectIdentifier) -> [Any]

    init(items: @escaping () -> [Item], preferences: @escaping (ObjectIdentifier) -> [Any] = { _ in [] }) {
        self.items = items
        self.preferences = preferences
    }

    static let none = _ViewOutputs { [] }

    /// Several made views, one after another.
    static func joined(_ outputs: [_ViewOutputs]) -> _ViewOutputs {
        return _ViewOutputs(
            items: { outputs.flatMap { $0.items() } }, preferences: { key in outputs.flatMap { $0.preferences(key) } })
    }

    /// The same with each item changed.
    func changing(_ change: @escaping (Item) -> Item) -> _ViewOutputs {
        return _ViewOutputs(items: { items().map(change) }, preferences: preferences)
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
    public var boundingRect: CGRect { return .zero }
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
