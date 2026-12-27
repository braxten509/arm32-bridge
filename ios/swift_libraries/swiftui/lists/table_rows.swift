// Turns table rows into the views used by the compact table.
//
// Used by Table, row builders, and programs with their own row types.
// Uses lazy list entries so cells are built as they come into view.
//
// Main parts, in order: row protocol, basic rows, and rows built from collections.

import Foundation

@preconcurrency @MainActor
public protocol TableRowContent<TableRowValue> {
    associatedtype TableRowValue: Identifiable = TableRowBody.TableRowValue
    associatedtype TableRowBody: TableRowContent
    var tableRowBody: TableRowBody { get }

    nonisolated static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs
    nonisolated static func _tableRowCount(inputs: _TableRowInputs) -> Int?
    nonisolated static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool
}

public struct _TableRowInputs {
    var view: _ViewInputs
    let cell: (Any) -> AnyView
    var offset = 0
    var decorate: (AnyView, Int) -> AnyView = { view, _ in view }
}

public struct _TableRowOutputs {
    let made: _ViewOutputs
}

extension TableRowContent {
    nonisolated public static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        return onMain {
            let body = inputs.view.node.reading { content.value.tableRowBody }
            return TableRowBody._makeRows(content: _GraphValue(body), inputs: inputs)
        }
    }

    nonisolated public static func _tableRowCount(inputs: _TableRowInputs) -> Int? { return nil }
    nonisolated public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool { return false }
}

extension TableRowContent where TableRowBody == Never {
    public var tableRowBody: Never { return fatalError("a built-in row has no body") }
}

extension Never: TableRowContent {
    @MainActor @preconcurrency public var tableRowBody: Never { return fatalError("Never has no table row body") }

    public typealias TableRowValue = Never
    public typealias TableRowBody = Never

    nonisolated public static func _makeRows(content: _GraphValue<Never>, inputs: _TableRowInputs) -> _TableRowOutputs {
        return _TableRowOutputs(made: .none)
    }

    nonisolated public static func _tableRowCount(inputs: _TableRowInputs) -> Int? { return 0 }
    nonisolated public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool { return false }
}

nonisolated public struct TableRow<Value: Identifiable>: TableRowContent {
    let value: Value
    public typealias TableRowValue = Value
    public typealias TableRowBody = Never

    public init(_ value: Value) { self.value = value }

    public static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        let value = content.value.value
        let identity = AnyHashable(value.id)
        let made = listed(identity, inputs.view, identity, isList: false) { inside in
            return make(inputs.decorate(inputs.cell(value), inputs.offset).id(value.id), identity, inside)
        }
        return _TableRowOutputs(made: made)
    }

    public static func _tableRowCount(inputs: _TableRowInputs) -> Int? { return 1 }
    public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool { return false }
}

nonisolated public struct EmptyTableRowContent<Value: Identifiable>: TableRowContent {
    public typealias TableRowValue = Value
    public typealias TableRowBody = Never
    public static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        return _TableRowOutputs(made: .none)
    }

    public static func _tableRowCount(inputs: _TableRowInputs) -> Int? { return 0 }
    public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool { return false }
}

nonisolated public struct TableForEachContent<Data: RandomAccessCollection>: TableRowContent
where Data.Element: Identifiable {
    let data: Data
    public typealias TableRowValue = Data.Element

    public var tableRowBody: some TableRowContent {
        return ForEach<Data, Data.Element.ID, TableRow<Data.Element>>.create(data, content: TableRow.init)
    }
}

nonisolated public struct TableOutlineGroupContent<Data: RandomAccessCollection>: TableRowContent
where Data.Element: Identifiable {
    let data: Data
    let children: KeyPath<Data.Element, Data?>
    public typealias TableRowValue = Data.Element

    public var tableRowBody: some TableRowContent {
        return OutlineGroup<Data, Data.Element.ID, TableRow<Data.Element>, TableRow<Data.Element>,
            TableRow<Data.Element>>(data, children: children)
    }
}

@preconcurrency @MainActor
public protocol DynamicTableRowContent: TableRowContent {
    associatedtype Data: Collection
    var data: Data { get }
}

extension ForEach: TableRowContent where Content: TableRowContent {
    public typealias TableRowValue = Content.TableRowValue
    public typealias TableRowBody = Never

    nonisolated public static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        let list = content.value
        let made = list.data.enumerated().map { offset, element in
            let identity = AnyHashable(list.identifier(element))
            return listed(identity, inputs.view, identity, isList: false) { inside in
                let holder = inside.node.child(identity, Content.self)
                holder.environment = inside.environment
                let result = holder.remaking {
                    var next = inputs
                    next.view = inside.at(holder)
                    next.offset = offset
                    next.view.around.isLazy = false
                    let value = holder.reading { list.content(element) }
                    return Content._makeRows(content: _GraphValue(value), inputs: next).made
                }
                holder.outputs = result
                return result
            }
        }
        return _TableRowOutputs(made: .joined(made))
    }

    nonisolated public static func _tableRowCount(inputs: _TableRowInputs) -> Int? {
        return Content._tableRowCount(inputs: inputs) == 0 ? 0 : nil
    }

    nonisolated public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool {
        return Content._containsOutlineSymbol(inputs: inputs)
    }
}

extension ForEach: DynamicTableRowContent where Content: TableRowContent {}

extension ForEach where Content: TableRowContent {
    @_disfavoredOverload
    nonisolated public init<Value: Identifiable>(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @TableRowBuilder<Value> content: @escaping (Data.Element) -> Content
    ) where Value == Content.TableRowValue {
        self = .create(data, id: id, content: content)
    }

    @_disfavoredOverload
    nonisolated public init<Value: Identifiable>(
        _ data: Data, @TableRowBuilder<Value> content: @escaping (Data.Element) -> Content
    ) where Value == Content.TableRowValue, Data.Element: Identifiable, ID == Data.Element.ID {
        self = .create(data, content: content)
    }

    @_disfavoredOverload
    nonisolated public init(_ data: Data)
    where Data.Element: Identifiable, ID == Data.Element.ID, Content == TableRow<Data.Element> {
        self = .create(data, content: TableRow.init)
    }

    @_disfavoredOverload
    nonisolated public init<Value: Identifiable>(
        _ data: Range<Int>, @TableRowBuilder<Value> content: @escaping (Int) -> Content
    ) where Data == Range<Int>, ID == Int, Value == Content.TableRowValue {
        self = .create(data, content: content)
    }
}
