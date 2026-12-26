// Views that hold any number of others and see each of them: the ground stacks and grids stand on.
//
// Used by `stacks.swift`, by layouts, and by programs that take a view apart themselves.
//
// Main parts, in order: the protocols for what does something with the views, `Tree`, which holds
// both, and `_VariadicView_Children`, the views one by one.

public protocol _VariadicView_Root {
    static var _viewListOptions: Int { get }
}

extension _VariadicView_Root {
    public static var _viewListOptions: Int { return 0 }
    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? { return nil }
}

@preconcurrency
@MainActor
public protocol _VariadicView_ViewRoot: _VariadicView_Root {
    nonisolated static func _makeView(
        root: _GraphValue<Self>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs
    nonisolated static func _makeViewList(
        root: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs
    nonisolated static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int?
    associatedtype Body: View
    @ViewBuilder
    func body(children: _VariadicView.Children) -> Body
}

extension _VariadicView_ViewRoot {
    /// Runs a program's own body with the views it gets.
    nonisolated public static func _makeView(
        root: _GraphValue<Self>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs {
        let inside = inputs.at(inputs.node.child("children", Self.self))
        let made = inside.node.remaking { body(_Graph(), inside).made }
        return onMain {
            let children = _VariadicView_Children(made.items(), made)
            return make(inputs.node.reading { root.value.body(children: children) }, 0, inputs)
        }
    }

    nonisolated public static func _makeViewList(
        root: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(
            made: _makeView(root: root, inputs: inputs.inputs) { body($0, _ViewListInputs(inputs: $1)) })
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? { return nil }
}

extension _VariadicView_ViewRoot where Body == Never {
    public func body(children: _VariadicView.Children) -> Never { fatalError("\(Self.self) has no body") }
}

public protocol _VariadicView_UnaryViewRoot: _VariadicView_ViewRoot {}
public protocol _VariadicView_MultiViewRoot: _VariadicView_ViewRoot {}

public enum _VariadicView {
    public typealias Root = _VariadicView_Root
    public typealias ViewRoot = _VariadicView_ViewRoot
    public typealias Children = _VariadicView_Children
    public typealias UnaryViewRoot = _VariadicView_UnaryViewRoot
    public typealias MultiViewRoot = _VariadicView_MultiViewRoot

    /// A way to show views, with the views it is for.
    @frozen
    public struct Tree<Root: _VariadicView_Root, Content> {
        public var root: Root
        public var content: Content

        @inlinable
        package init(root: Root, content: Content) {
            self.root = root
            self.content = content
        }

        @inlinable
        public init(_ root: Root, @ViewBuilder content: () -> Content) {
            self.root = root
            self.content = content()
        }
    }
}

extension _VariadicView.Tree: View where Root: _VariadicView_ViewRoot, Content: View {
    public typealias Body = Never
    nonisolated public static func _makeView(
        view: _GraphValue<_VariadicView.Tree<Root, Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let tree = view.value
        return Root._makeView(root: _GraphValue(tree.root), inputs: inputs) { _, inputs in
            var inputs = inputs
            inputs.around.isListed = true
            return _ViewListOutputs(made: make(tree.content, "content", inputs))
        }
    }
}

/// The views in a tree, for code that wants them one by one.
public struct _VariadicView_Children {
    fileprivate let items: [Item]
    fileprivate let made: _ViewOutputs

    fileprivate init(_ items: [Item], _ made: _ViewOutputs) {
        self.items = items
        self.made = made
    }
}

extension _VariadicView_Children: View {
    public typealias Body = Never
    nonisolated public static func _makeView(
        view: _GraphValue<_VariadicView_Children>, inputs: _ViewInputs
    ) -> _ViewOutputs { return view.value.made }
}

extension _VariadicView_Children: RandomAccessCollection {
    nonisolated public struct Element: View, Identifiable {
        fileprivate let made: _ViewOutputs
        fileprivate let index: Int
        fileprivate var traits: [ObjectIdentifier: Any]
        public let id: AnyHashable
        public typealias Body = Never
        public typealias ID = AnyHashable

        nonisolated public func id<Known: Hashable>(as type: Known.Type = Known.self) -> Known? { return id as? Known }

        nonisolated public subscript<Trait: _ViewTraitKey>(key: Trait.Type) -> Trait.Value {
            get { return (traits[ObjectIdentifier(key)] as? Kept<Trait.Value>)?.value ?? Trait.defaultValue }
            set { traits[ObjectIdentifier(key)] = Kept(value: newValue) }
        }

        public static func _makeView(
            view: _GraphValue<_VariadicView_Children.Element>, inputs: _ViewInputs
        ) -> _ViewOutputs {
            let element = view.value
            return _ViewOutputs(
                items: {
                    let items = element.made.items()
                    guard items.indices.contains(element.index) else { return [] }
                    var item = items[element.index]
                    item.traits = element.traits
                    return [item]
                }, preferences: { element.index == 0 ? element.made.preferences($0) : [] })
        }
    }

    public var startIndex: Int { return 0 }
    public var endIndex: Int { return items.count }
    public subscript(index: Int) -> Element {
        let item = items[index]
        return Element(made: made, index: index, traits: item.traits, id: item.identity ?? AnyHashable(index))
    }
}
