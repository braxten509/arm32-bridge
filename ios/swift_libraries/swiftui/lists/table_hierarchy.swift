// Shows disclosure rows, outlines, and section headings in tables.
//
// Used by tables with hierarchical or grouped rows.
// Uses the same outline and section rules as lists.
//
// Main parts, in order: disclosure rows, outline rows, and sections.

import Foundation

nonisolated public struct DisclosureTableRow<Label: TableRowContent, Content: TableRowContent>: TableRowContent
where Label.TableRowValue == Content.TableRowValue {
    public typealias TableRowValue = Label.TableRowValue
    let label: Label
    let content: () -> Content
    let isExpanded: Binding<Bool>?

    public init<Value>(
        _ value: Value, isExpanded: Binding<Bool>? = nil, @TableRowBuilder<Value> content: @escaping () -> Content
    ) where Label == TableRow<Value>, Value == Content.TableRowValue {
        self.label = TableRow(value)
        self.content = content
        self.isExpanded = isExpanded
    }

    public var tableRowBody: some TableRowContent {
        return TableBranch(label: label, content: content, isExpanded: isExpanded)
    }

    public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool { return true }
}

private nonisolated struct TableBranch<Label: TableRowContent, Content: TableRowContent>: TableRowContent
where Label.TableRowValue == Content.TableRowValue {
    typealias TableRowValue = Label.TableRowValue
    typealias TableRowBody = Never

    let label: Label
    let content: () -> Content
    let isExpanded: Binding<Bool>?

    static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool { return true }

    static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        let branch = content.value
        let node = inputs.view.node
        let state = node.kept["table branch"] as? KeptValue<Bool> ?? KeptValue(false)
        node.kept["table branch"] = state
        let expanded = branch.isExpanded ?? Binding(location: state, value: state.read())
        let shown = expanded.wrappedValue
        let decorated = _TableRowInputs(view: inputs.view, cell: { value in
            let label = inputs.cell(value)
            return AnyView(DisclosureGroup(isExpanded: expanded, content: { EmptyView() }, label: { label }))
        })
        let header = makeTableRows(branch.label, decorated)
        guard shown else { return header }
        let child = node.child("children", Content.self)
        child.environment = inputs.view.environment
        var inside = inputs
        inside.view = inputs.view.at(child)
        let children = child.remaking {
            makeTableRows(child.reading(branch.content), inside)
        }
        return _TableRowOutputs(made: .joined([header.made, children.made.changing { item in
            var item = item
            let depth = item.trait(DepthTraitKey.self)
            item.traits[ObjectIdentifier(DepthTraitKey.self)] = Kept(value: depth + 1)
            return item
        }]))
    }
}

extension OutlineGroup where ID == Data.Element.ID, Parent: TableRowContent, Parent == Leaf, Leaf == Subgroup,
    Data.Element == Parent.TableRowValue {
    public init<Element>(
        _ root: Element, children: KeyPath<Element, Data?>
    ) where Parent == TableRow<Element>, Element == Data.Element {
        self.init(root, id: \.id, children: children, content: TableRow.init)
    }

    public init<Element>(
        _ data: Data, children: KeyPath<Element, Data?>
    ) where Parent == TableRow<Element>, Element == Data.Element {
        self.init(data, id: \.id, children: children, content: TableRow.init)
    }

    public init<Element>(
        _ root: Element, children: KeyPath<Element, Data?>,
        @TableRowBuilder<Element> content: @escaping (Element) -> Leaf
    ) where Element == Data.Element {
        self.init(root, id: \.id, children: children, content: content)
    }

    public init<Element>(
        _ data: Data, children: KeyPath<Element, Data?>, @TableRowBuilder<Element> content: @escaping (Element) -> Leaf
    ) where Element == Data.Element {
        self.init(data, id: \.id, children: children, content: content)
    }

    public init<Element>(
        _ root: Element, id: KeyPath<Element, ID>, children: KeyPath<Element, Data?>,
        @TableRowBuilder<Element> content: @escaping (Element) -> Leaf
    ) where Element == Data.Element {
        self.init(roots: { [root] }, identify: { $0[keyPath: id] },
                  children: { $0[keyPath: children].map(Array.init) }, leaf: content)
    }

    public init<Element>(
        _ data: Data, id: KeyPath<Element, ID>, children: KeyPath<Element, Data?>,
        @TableRowBuilder<Element> content: @escaping (Element) -> Leaf
    ) where Element == Data.Element {
        self.init(roots: { Array(data) }, identify: { $0[keyPath: id] },
                  children: { $0[keyPath: children].map(Array.init) }, leaf: content)
    }
}

extension OutlineGroup: TableRowContent where ID == Data.Element.ID, Parent: TableRowContent, Parent == Leaf,
    Leaf == Subgroup, Data.Element == Parent.TableRowValue {
    public typealias TableRowValue = Leaf.TableRowValue

    public var tableRowBody: some TableRowContent {
        return TableOutlineRows(roots: roots, identify: identify, children: children, leaf: leaf)
    }

    nonisolated public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool { return true }
}

private nonisolated struct TableOutlineRows<Leaf: TableRowContent, ID: Hashable>: TableRowContent {
    typealias Element = Leaf.TableRowValue
    typealias TableRowValue = Element
    typealias TableRowBody = Never

    let roots: () -> [Element]
    let identify: (Element) -> ID
    let children: (Element) -> [Element]?
    let leaf: (Element) -> Leaf

    static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        let outline = content.value
        let rows = OutlineRows(
            roots: outline.roots, identify: outline.identify, children: outline.children
        ) { element in
            TableRowBridge(row: outline.leaf(element), cell: inputs.cell)
        }
        return _TableRowOutputs(made: make(rows, "outline", inputs.view))
    }
}

nonisolated struct TableRowBridge<Row: TableRowContent>: View {
    let row: Row
    let cell: (Any) -> AnyView
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return makeTableRows(view.value.row, _TableRowInputs(view: inputs, cell: view.value.cell)).made
    }
}

nonisolated public struct TableHeaderRowContent<Value: Identifiable, Content: View>: TableRowContent {
    public typealias TableRowValue = Value
    let content: Content

    public var tableRowBody: some TableRowContent { return TableHeader<Value, Content>(content: content) }

    public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool { return false }
}

private nonisolated struct TableHeader<Value: Identifiable, Content: View>: TableRowContent {
    typealias TableRowValue = Value
    typealias TableRowBody = Never
    let content: Content

    static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        return _TableRowOutputs(made: listed(content.value.content, "header", inputs.view))
    }
}

extension Section: TableRowContent
where Parent: TableRowContent, Content: TableRowContent, Footer: TableRowContent {
    public typealias TableRowValue = Content.TableRowValue
    public typealias TableRowBody = Never

    nonisolated public static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        let section = content.value
        let cell = inputs.cell
        let header = TableRowBridge(row: section.header, cell: cell)
        let body = TableRowBridge(row: section.content, cell: cell)
        let footer = TableRowBridge(row: section.footer, cell: cell)
        let view = Section<TableRowBridge<Parent>, TableRowBridge<Content>, TableRowBridge<Footer>>
            .create(isExpanded: section.isExpanded, content: body, header: header, footer: footer)
        return _TableRowOutputs(made: make(view, "table section", inputs.view))
    }

    nonisolated public static func _tableRowCount(inputs: _TableRowInputs) -> Int? { return nil }
    nonisolated public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool {
        return Content._containsOutlineSymbol(inputs: inputs)
    }
}

extension Section where Parent: TableRowContent, Content: TableRowContent {
    nonisolated public init<Value, Header>(
        isExpanded: Binding<Bool>, @TableRowBuilder<Value> content: () -> Content, @ViewBuilder header: () -> Header
    ) where Parent == TableHeaderRowContent<Value, Header>, Footer == EmptyTableRowContent<Value>,
        Content: TableRowContent, Value == Content.TableRowValue, Header: View {
        self = .create(isExpanded: isExpanded, content: content(), header: Parent(content: header()), footer: Footer())
    }

    nonisolated public init<Value>(
        _ titleKey: LocalizedStringKey, isExpanded: Binding<Bool>, @TableRowBuilder<Value> content: () -> Content
    ) where Parent == TableHeaderRowContent<Value, Text>, Footer == EmptyTableRowContent<Value>,
        Content: TableRowContent, Value == Content.TableRowValue {
        self.init(isExpanded: isExpanded, content: content) { Text(titleKey) }
    }

    @_disfavoredOverload
    nonisolated public init<Value, Title: StringProtocol>(
        _ title: Title, isExpanded: Binding<Bool>, @TableRowBuilder<Value> content: () -> Content
    ) where Parent == TableHeaderRowContent<Value, Text>, Footer == EmptyTableRowContent<Value>,
        Content: TableRowContent, Value == Content.TableRowValue {
        self.init(isExpanded: isExpanded, content: content) { Text(title) }
    }
}
