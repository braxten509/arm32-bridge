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
        return makeVariadicBody(root, inputs, body)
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

private func makeVariadicBody<Root: _VariadicView_ViewRoot>(
    _ root: _GraphValue<Root>, _ inputs: _ViewInputs, _ body: (_Graph, _ViewInputs) -> _ViewListOutputs
) -> _ViewOutputs {
    return onMain {
        picking(inputs, { inputs in body(_Graph(), inputs).made }) { views in
            root.value.body(children: _VariadicView_Children(views: views))
        }
    }
}

extension _VariadicView_UnaryViewRoot {
    nonisolated public static func _makeViewList(
        root: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(
            made: _makeView(root: root, inputs: inputs.inputs) { body($0, _ViewListInputs(inputs: $1)) })
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? { return 1 }
}

extension _VariadicView_MultiViewRoot {
    nonisolated public static func _makeView(
        root: _GraphValue<Self>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs {
        return makeVariadicBody(root, inputs, body)
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? {
        return Body.self == Never.self ? nil : Body._viewListCount(inputs: inputs)
    }
}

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
            tree.makeChildren(inputs)
        }
    }

    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        let tree = view.value
        return Root._makeViewList(root: _GraphValue(tree.root), inputs: inputs) { _, inputs in
            tree.makeChildren(inputs.inputs)
        }
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return Root._viewListCount(inputs: inputs, body: Content._viewListCount)
    }

    nonisolated private func makeChildren(_ inputs: _ViewInputs) -> _ViewListOutputs {
        var inputs = inputs
        inputs.around.isListed = true
        // A root that takes the views one by one has them made when it shows them.
        inputs.around.isLazy = inputs.around.gatherer == inputs.node.number
        if !inputs.around.isLazy { inputs.around.settingChanges = nil }
        inputs.around.sectionValues = []
        return _ViewListOutputs(made: make(content, "content", inputs))
    }
}

/// The views in a tree, for code that wants them one by one.
public struct _VariadicView_Children {
    let views: [PickedView]
}

extension _VariadicView_Children: View {
    public typealias Body = Never
    nonisolated public static func _makeView(
        view: _GraphValue<_VariadicView_Children>, inputs: _ViewInputs
    ) -> _ViewOutputs { return shown(view.value.map { ($0.id, $0) }, inputs) }
}

/// Shows views that were picked, one after another.
func shown<Shown: View>(_ views: [(name: AnyHashable, view: Shown)], _ inputs: _ViewInputs) -> _ViewOutputs {
    return comings(views.map { coming($0.view, $0.name, inputs, $0.name) }, inputs)
}

extension _VariadicView_Children: RandomAccessCollection {
    nonisolated public struct Element: View, Identifiable {
        fileprivate let view: PickedView
        fileprivate var traits: [ObjectIdentifier: Any]
        public var id: AnyHashable { return view.identity }
        public typealias Body = Never
        public typealias ID = AnyHashable

        nonisolated public func id<Known: Hashable>(as type: Known.Type = Known.self) -> Known? { return id as? Known }

        nonisolated public subscript<Trait: _ViewTraitKey>(key: Trait.Type) -> Trait.Value {
            get { return (traits[ObjectIdentifier(key)] as? Kept<Trait.Value>)?.value ?? Trait.defaultValue }
            set { traits[ObjectIdentifier(key)] = Kept(value: newValue) }
        }

        public static func _makeView(
            view: _GraphValue<_VariadicView_Children.Element>, inputs: _ViewInputs
        ) -> _ViewOutputs { return view.value.view.saying(view.value.traits).show(inputs) }
    }

    public var startIndex: Int { return 0 }
    public var endIndex: Int { return views.count }
    public subscript(index: Int) -> Element { return Element(view: views[index], traits: views[index].item.traits) }
}
