// Makes a view for each visible branch and leaf of a tree.
//
// Used by hierarchical lists and standalone outlines.
// Uses one stored open state per branch and the lazy row builder.
//
// Main parts, in order: outline data, collection and binding initializers, and row building.

import CoreGraphics

public struct OutlineGroup<Data: RandomAccessCollection, ID: Hashable, Parent, Leaf, Subgroup> {
    let roots: () -> [Data.Element]
    let identify: (Data.Element) -> ID
    let children: (Data.Element) -> [Data.Element]?
    let leaf: (Data.Element) -> Leaf
}

extension OutlineGroup where Parent: View, Parent == Leaf, Subgroup == DisclosureGroup<Parent,
OutlineSubgroupChildren> {
    public init<Element>(
        _ root: Element, id: KeyPath<Element, ID>, children: KeyPath<Element, Data?>,
        @ViewBuilder content: @escaping (Element) -> Leaf
    ) where Element == Data.Element {
        self.init(roots: { [root] }, identify: { $0[keyPath: id] },
                  children: { $0[keyPath: children].map(Array.init) }, leaf: content)
    }

    public init<Element>(
        _ data: Data, id: KeyPath<Element, ID>, children: KeyPath<Element, Data?>,
        @ViewBuilder content: @escaping (Element) -> Leaf
    ) where Element == Data.Element {
        self.init(roots: { Array(data) }, identify: { $0[keyPath: id] },
                  children: { $0[keyPath: children].map(Array.init) }, leaf: content)
    }

    public init<Collection, Element>(
        _ root: Binding<Element>, id: KeyPath<Element, ID>, children: WritableKeyPath<Element, Collection?>,
        @ViewBuilder content: @escaping (Binding<Element>) -> Leaf
    ) where Data == Binding<Collection>, Collection: MutableCollection & RandomAccessCollection,
        Element == Collection.Element {
        self.init(roots: { [root] }, identify: { $0.wrappedValue[keyPath: id] },
                  children: { Binding($0[dynamicMember: children]).map { Array($0) } }, leaf: content)
    }

    public init<Collection, Element>(
        _ data: Binding<Collection>, id: KeyPath<Element, ID>, children: WritableKeyPath<Element, Collection?>,
        @ViewBuilder content: @escaping (Binding<Element>) -> Leaf
    ) where Data == Binding<Collection>, Collection: MutableCollection & RandomAccessCollection,
        Element == Collection.Element {
        self.init(roots: { Array(data) }, identify: { $0.wrappedValue[keyPath: id] },
                  children: { Binding($0[dynamicMember: children]).map { Array($0) } }, leaf: content)
    }
}

extension OutlineGroup where ID == Data.Element.ID, Parent: View, Parent == Leaf,
    Subgroup == DisclosureGroup<Parent, OutlineSubgroupChildren>, Data.Element: Identifiable {
    public init<Element>(
        _ root: Element, children: KeyPath<Element, Data?>, @ViewBuilder content: @escaping (Element) -> Leaf
    ) where Element == Data.Element, Element: Identifiable {
        self.init(root, id: \.id, children: children, content: content)
    }

    public init<Element>(
        _ data: Data, children: KeyPath<Element, Data?>, @ViewBuilder content: @escaping (Element) -> Leaf
    ) where Element == Data.Element, Element: Identifiable {
        self.init(data, id: \.id, children: children, content: content)
    }

    public init<Collection, Element>(
        _ root: Binding<Element>, children: WritableKeyPath<Element, Collection?>,
        @ViewBuilder content: @escaping (Binding<Element>) -> Leaf
    ) where Data == Binding<Collection>, ID == Element.ID, Collection: MutableCollection & RandomAccessCollection,
        Element: Identifiable, Element == Collection.Element {
        self.init(root, id: \.id, children: children, content: content)
    }

    public init<Collection, Element>(
        _ data: Binding<Collection>, children: WritableKeyPath<Element, Collection?>,
        @ViewBuilder content: @escaping (Binding<Element>) -> Leaf
    ) where Data == Binding<Collection>, ID == Element.ID, Collection: MutableCollection & RandomAccessCollection,
        Element: Identifiable, Element == Collection.Element {
        self.init(data, id: \.id, children: children, content: content)
    }
}

extension OutlineGroup: View where Parent: View, Leaf: View, Subgroup: View {
    public var body: some View {
        OutlineRows(roots: roots, identify: identify, children: children, leaf: leaf)
    }
}

extension OutlineGroup: ListShaped { static var isList: Bool { true } }

nonisolated struct OutlineRows<Element, ID: Hashable, Leaf: View>: View {
    let roots: () -> [Element]
    let identify: (Element) -> ID
    let children: (Element) -> [Element]?
    let leaf: (Element) -> Leaf
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        let state = inputs.node.kept["branches"] as? KeptValue<Set<[ID]>> ?? KeptValue([])
        inputs.node.kept["branches"] = state
        let expanded = state.read()
        var rows: [_ViewOutputs] = []
        func add(_ elements: [Element], _ ancestors: [ID]) {
            for element in elements {
                let identity = value.identify(element)
                let path = ancestors + [identity]
                let branch = value.children(element)
                let isExpanded = expanded.contains(path)
                rows.append(listed(AnyHashable(path), inputs, AnyHashable(identity), isList: false) { inside in
                    onMain {
                        let label = inside.node.reading { value.leaf(element) }
                        let row = OutlineRow(
                            label: label, isBranch: branch != nil, isExpanded: isExpanded,
                            depth: ancestors.count, indent: !inside.environment[IsInListKey.self]) {
                                var opened = state.read()
                                if opened.contains(path) { opened.remove(path) } else { opened.insert(path) }
                                state.write(opened, .now)
                            }
                        return make(row.id(identity)._trait(DepthTraitKey.self, ancestors.count),
                                    AnyHashable(path), inside)
                    }
                })
                if isExpanded, let branch { add(branch, path) }
            }
        }
        add(value.roots(), [])
        return .joined(rows)
    }
}

private struct OutlineRow<Label: View>: View {
    let label: Label
    let isBranch: Bool
    let isExpanded: Bool
    let depth: Int
    let indent: Bool
    let toggle: () -> Void

    var body: some View {
        HStack {
            label
            if isBranch {
                Spacer()
                Button(action: { withAnimation { toggle() } }) {
                    _DisclosureIndicator(isExpanded: isExpanded)
                }
                .buttonStyle(.plain)
            }
        }
        .padding(.leading, indent ? CGFloat(depth) * 16 : 0)
    }
}
