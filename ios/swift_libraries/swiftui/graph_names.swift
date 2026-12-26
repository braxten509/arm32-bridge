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

/// What a view or a modifier is made from: its own node, and the settings around it.
public struct _ViewInputs {
    let node: Node
    var environment: EnvironmentValues
}

/// What a view shows. The node gives it anew for each layout, as parts below may have changed.
public struct _ViewOutputs {
    let items: () -> [Item]

    static let none = _ViewOutputs { [] }
}

public struct _ViewListInputs {}
public struct _ViewListOutputs {}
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

/// Settings of one change. Ours never animate, so it only carries what a program put in.
@frozen
public struct Transaction {
    @usableFromInline
    package var plist: PropertyList

    @inlinable
    public init() { plist = PropertyList() }

    public var animation: Animation? {
        get { return nil }
        set {}
    }

    public var disablesAnimations: Bool {
        get { return true }
        set {}
    }

    public var isContinuous: Bool {
        get { return false }
        set {}
    }
}

@usableFromInline
@frozen
package struct PropertyList {
    @usableFromInline
    internal var elements: Element?

    @inlinable
    package init() { elements = nil }

    @usableFromInline
    package class Element {
        package init() {}
    }
}
