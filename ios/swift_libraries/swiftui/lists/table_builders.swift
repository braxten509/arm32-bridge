// Collects table row and column expressions into ordered groups.
//
// Used by table builders and by programs that compose table content.
// Uses the row and column protocols to build each part in turn.
//
// Main parts, in order: tuple storage, conditional content, and builders.

import Foundation

@frozen
nonisolated public struct TupleTableRowContent<Value: Identifiable, Content>: TableRowContent {
    public typealias TableRowValue = Value
    public typealias TableRowBody = Never
    public var value: Content

    @usableFromInline
    internal init(_ value: Content, ofType: Value.Type) { self.value = value }

    public static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        let outputs = Mirror(reflecting: content.value.value).children.enumerated().compactMap { number, child in
            guard let part = child.value as? any TableRowContent else { return nil as _ViewOutputs? }
            let holder = inputs.view.node.child(number, type(of: part))
            holder.environment = inputs.view.environment
            var inside = inputs
            inside.view = inside.view.at(holder)
            return holder.remaking { makeTableRows(part, inside).made }
        }
        return _TableRowOutputs(made: .joined(outputs))
    }

    public static func _tableRowCount(inputs: _TableRowInputs) -> Int? { return nil }
    public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool { return false }
}

@frozen
nonisolated public struct TupleTableColumnContent<RowValue: Identifiable, Sort: SortComparator, Content>:
    TableColumnContent {
    public typealias TableRowValue = RowValue
    public typealias TableColumnSortComparator = Sort
    public typealias TableColumnBody = Never
    public var value: Content

    @usableFromInline
    internal init(_ value: Content, valueType: RowValue.Type, sortType: Sort.Type) { self.value = value }

    public static func _makeContent(content: _GraphValue<Self>, inputs: _TableColumnInputs) -> _TableColumnOutputs {
        let columns = Mirror(reflecting: content.value.value).children.flatMap { child -> [TableColumnDisplay] in
            guard let part = child.value as? any TableColumnContent else { return [] }
            return makeTableColumns(part, inputs).columns
        }
        return _TableColumnOutputs(columns: columns)
    }

    public static func _tableColumnCount(inputs: _TableColumnInputs) -> Int? { return nil }
}

func makeTableRows<Content: TableRowContent>(_ content: Content, _ inputs: _TableRowInputs) -> _TableRowOutputs {
    return Content._makeRows(content: _GraphValue(content), inputs: inputs)
}

func makeTableColumns<Content: TableColumnContent>(
    _ content: Content, _ inputs: _TableColumnInputs
) -> _TableColumnOutputs {
    return Content._makeContent(content: _GraphValue(content), inputs: inputs)
}

extension Optional: TableRowContent where Wrapped: TableRowContent {
    public typealias TableRowValue = Wrapped.TableRowValue
    public typealias TableRowBody = Never

    nonisolated public static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        return content.value.map { makeTableRows($0, inputs) } ?? _TableRowOutputs(made: .none)
    }

    nonisolated public static func _tableRowCount(inputs: _TableRowInputs) -> Int? { return nil }
    nonisolated public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool {
        return Wrapped._containsOutlineSymbol(inputs: inputs)
    }
}

extension Optional: TableColumnContent where Wrapped: TableColumnContent {
    public typealias TableRowValue = Wrapped.TableRowValue
    public typealias TableColumnSortComparator = Wrapped.TableColumnSortComparator
    public typealias TableColumnBody = Never

    nonisolated public static func _makeContent(content: _GraphValue<Self>, inputs: _TableColumnInputs)
        -> _TableColumnOutputs {
        return content.value.map { makeTableColumns($0, inputs) } ?? _TableColumnOutputs(columns: [])
    }

    nonisolated public static func _tableColumnCount(inputs: _TableColumnInputs) -> Int? { return nil }
}

extension _ConditionalContent: TableRowContent where TrueContent: TableRowContent, FalseContent: TableRowContent {
    nonisolated public init(storage: Storage) { self.storage = storage }

    public typealias TableRowValue = TrueContent.TableRowValue
    public typealias TableRowBody = Never

    nonisolated public static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        switch content.value.storage {
        case let .trueContent(value): return makeTableRows(value, inputs)
        case let .falseContent(value): return makeTableRows(value, inputs)
        }
    }

    nonisolated public static func _tableRowCount(inputs: _TableRowInputs) -> Int? { return nil }
    nonisolated public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool {
        return TrueContent._containsOutlineSymbol(inputs: inputs) || FalseContent._containsOutlineSymbol(inputs: inputs)
    }
}

extension _ConditionalContent: TableColumnContent
where TrueContent: TableColumnContent, FalseContent: TableColumnContent {
    nonisolated public init(storage: Storage) { self.storage = storage }

    public typealias TableRowValue = TrueContent.TableRowValue
    public typealias TableColumnSortComparator = TrueContent.TableColumnSortComparator
    public typealias TableColumnBody = Never

    nonisolated public static func _makeContent(content: _GraphValue<Self>, inputs: _TableColumnInputs)
        -> _TableColumnOutputs {
        switch content.value.storage {
        case let .trueContent(value): return makeTableColumns(value, inputs)
        case let .falseContent(value): return makeTableColumns(value, inputs)
        }
    }

    nonisolated public static func _tableColumnCount(inputs: _TableColumnInputs) -> Int? { return nil }
}

extension Group: TableRowContent where Content: TableRowContent {
    public typealias TableRowValue = Content.TableRowValue
    public typealias TableRowBody = Never

    @_disfavoredOverload
    nonisolated public init<Value: Identifiable>(@TableRowBuilder<Value> content: () -> Content)
    where Value == Content.TableRowValue {
        self.init(_content: content())
    }

    nonisolated public static func _makeRows(content: _GraphValue<Self>, inputs: _TableRowInputs) -> _TableRowOutputs {
        return makeTableRows(content.value.content, inputs)
    }

    nonisolated public static func _tableRowCount(inputs: _TableRowInputs) -> Int? {
        return Content._tableRowCount(inputs: inputs)
    }

    nonisolated public static func _containsOutlineSymbol(inputs: _TableRowInputs) -> Bool {
        return Content._containsOutlineSymbol(inputs: inputs)
    }
}

extension Group: TableColumnContent where Content: TableColumnContent {
    public typealias TableRowValue = Content.TableRowValue
    public typealias TableColumnSortComparator = Content.TableColumnSortComparator
    public typealias TableColumnBody = Never

    @_disfavoredOverload
    nonisolated public init<Value: Identifiable, Sort: SortComparator>(
        @TableColumnBuilder<Value, Sort> content: () -> Content
    )
    where Value == Content.TableRowValue, Sort == Content.TableColumnSortComparator {
        self.init(_content: content())
    }

    nonisolated public static func _makeContent(content: _GraphValue<Self>, inputs: _TableColumnInputs)
        -> _TableColumnOutputs {
        return makeTableColumns(content.value.content, inputs)
    }
}

@resultBuilder
public struct TableRowBuilder<Value: Identifiable> {
    public static func buildExpression<Content: TableRowContent>(_ content: Content) -> Content
    where Value == Content.TableRowValue { return content }

    public static func buildBlock<Content: TableRowContent>(_ content: Content) -> Content
    where Value == Content.TableRowValue { return content }

    public static func buildBlock() -> EmptyTableRowContent<Value> { return EmptyTableRowContent() }

    public static func buildIf<Content: TableRowContent>(_ content: Content?) -> Content?
    where Value == Content.TableRowValue { return content }

    public static func buildEither<First: TableRowContent, Second: TableRowContent>(
        first: First
    ) -> _ConditionalContent<First, Second>
    where Value == First.TableRowValue, First.TableRowValue == Second.TableRowValue {
        return _ConditionalContent(storage: .trueContent(first))
    }

    public static func buildEither<First: TableRowContent, Second: TableRowContent>(
        second: Second
    ) -> _ConditionalContent<First, Second>
    where Value == First.TableRowValue, First.TableRowValue == Second.TableRowValue {
        return _ConditionalContent(storage: .falseContent(second))
    }

    public static func buildLimitedAvailability(
        _ content: some TableRowContent<Value>
    ) -> some TableRowContent<Value> {
        return content
    }
}

@resultBuilder
public struct TableColumnBuilder<RowValue: Identifiable, Sort: SortComparator> {
    public static func buildExpression<Column: TableColumnContent>(_ column: Column) -> Column
    where RowValue == Column.TableRowValue, Sort == Column.TableColumnSortComparator { return column }

    @_disfavoredOverload
    public static func buildExpression<Column: TableColumnContent>(_ column: Column) -> Column
    where RowValue == Column.TableRowValue, Column.TableColumnSortComparator == Never { return column }

    public static func buildBlock<Column: TableColumnContent>(_ column: Column) -> Column
    where RowValue == Column.TableRowValue, Sort == Column.TableColumnSortComparator { return column }

    @_disfavoredOverload
    public static func buildBlock<Column: TableColumnContent>(_ column: Column) -> Column
    where RowValue == Column.TableRowValue, Column.TableColumnSortComparator == Never { return column }

    public static func buildIf<Column: TableColumnContent>(_ content: Column?) -> Column?
    where RowValue == Column.TableRowValue { return content }

    public static func buildEither<First: TableColumnContent, Second: TableColumnContent>(
        first: First
    ) -> _ConditionalContent<First, Second>
    where RowValue == First.TableRowValue, First.TableRowValue == Second.TableRowValue,
        First.TableColumnSortComparator == Second.TableColumnSortComparator {
        return _ConditionalContent(storage: .trueContent(first))
    }

    public static func buildEither<First: TableColumnContent, Second: TableColumnContent>(
        second: Second
    ) -> _ConditionalContent<First, Second>
    where RowValue == First.TableRowValue, First.TableRowValue == Second.TableRowValue,
        First.TableColumnSortComparator == Second.TableColumnSortComparator {
        return _ConditionalContent(storage: .falseContent(second))
    }

    public static func buildLimitedAvailability(
        _ content: any TableColumnContent<RowValue, Sort>
    ) -> some TableColumnContent<RowValue, Sort> {
        return LimitedAvailabilityTableColumnContent(erasing: content)
    }
}

public class LimitedAvailabilityTableColumnContentStorageBase {
    var content: any TableColumnContent

    init(_ content: any TableColumnContent) { self.content = content }
}

nonisolated public struct LimitedAvailabilityTableColumnContent<Value: Identifiable, Sort: SortComparator>:
    TableColumnContent {
    let storage: LimitedAvailabilityTableColumnContentStorageBase
    public typealias TableRowValue = Value
    public typealias TableColumnSortComparator = Sort

    public init(erasing content: any TableColumnContent<Value, Sort>) {
        self.storage = LimitedAvailabilityTableColumnContentStorageBase(content)
    }

    public var tableColumnBody: Never { return fatalError("an erased column has no body") }

    public static func _makeContent(content: _GraphValue<Self>, inputs: _TableColumnInputs) -> _TableColumnOutputs {
        return makeTableColumns(content.value.storage.content, inputs)
    }
}
