// Defines how columns are aligned and how their settings are saved.
//
// Used by table styles and programs that remember column settings.
// Uses the same settings for initial display and later changes.
//
// Main parts, in order: alignment, customization permissions, saved values, and column modifiers.

import Foundation

public struct TableColumnAlignment: Hashable, Sendable {
    private enum Kind: Hashable, Sendable { case automatic, leading, center, trailing, numeric }
    private let kind: Kind
    private let numberingSystem: Locale.NumberingSystem?

    public static var automatic: Self { Self(kind: .automatic, numberingSystem: nil) }
    public static var leading: Self { Self(kind: .leading, numberingSystem: nil) }
    public static var center: Self { Self(kind: .center, numberingSystem: nil) }
    public static var trailing: Self { Self(kind: .trailing, numberingSystem: nil) }
    public static var numeric: Self { Self(kind: .numeric, numberingSystem: nil) }
    public static func numeric(_ numberingSystem: Locale.NumberingSystem) -> Self {
        return Self(kind: .numeric, numberingSystem: numberingSystem)
    }

    var alignment: Alignment {
        switch kind {
        case .automatic, .leading: return .leading
        case .center: return .center
        case .trailing, .numeric: return .trailing
        }
    }
}

public struct TableColumnCustomizationBehavior: SetAlgebra, Sendable {
    public typealias Element = Self
    private var flags: UInt8

    public init() { flags = 0 }
    private init(_ flags: UInt8) { self.flags = flags }

    public static let reorder = Self(1)
    public static let resize = Self(2)
    public static let visibility = Self(4)
    public static var all: Self { [.reorder, .resize, .visibility] }

    public func contains(_ member: Self) -> Bool { flags & member.flags == member.flags }
    public func union(_ other: Self) -> Self { Self(flags | other.flags) }
    public func intersection(_ other: Self) -> Self { Self(flags & other.flags) }
    public func symmetricDifference(_ other: Self) -> Self { Self(flags ^ other.flags) }
    public mutating func insert(_ newMember: Self) -> (inserted: Bool, memberAfterInsert: Self) {
        let inserted = !contains(newMember)
        formUnion(newMember)
        return (inserted, newMember)
    }

    public mutating func remove(_ member: Self) -> Self? {
        guard contains(member) else { return nil }
        flags &= ~member.flags
        return member
    }

    public mutating func update(with newMember: Self) -> Self? {
        return insert(newMember).inserted ? nil : newMember
    }

    public mutating func formUnion(_ other: Self) { flags |= other.flags }
    public mutating func formIntersection(_ other: Self) { flags &= other.flags }
    public mutating func formSymmetricDifference(_ other: Self) { flags ^= other.flags }
}

public struct TableColumnCustomization<RowValue: Identifiable>: Equatable, Sendable, Codable {
    private enum Choice: String, Codable, Sendable { case shown, hidden }

    private var choices: [String: Choice] = [:]
    private var order: [String] = []

    public init() {}

    public subscript(visibility id: String) -> Visibility {
        get {
            switch choices[id] {
            case .shown: return .visible
            case .hidden: return .hidden
            case nil: return .automatic
            }
        }
        set {
            switch newValue {
            case .visible: choices[id] = .shown
            case .hidden: choices[id] = .hidden
            case .automatic: choices[id] = nil
            }
        }
    }

    public mutating func resetOrder() { order.removeAll() }
}

private nonisolated struct ChangedTableColumn<Column: TableColumnContent>: TableColumnContent {
    let column: Column
    let change: (inout TableColumnDisplay) -> Void
    typealias TableRowValue = Column.TableRowValue
    typealias TableColumnSortComparator = Column.TableColumnSortComparator
    typealias TableColumnBody = Never

    static func _makeContent(content: _GraphValue<Self>, inputs: _TableColumnInputs) -> _TableColumnOutputs {
        var made = makeTableColumns(content.value.column, inputs)
        for index in made.columns.indices { content.value.change(&made.columns[index]) }
        return made
    }
}

extension TableColumnContent {
    public func alignment(_ alignment: TableColumnAlignment)
        -> some TableColumnContent<TableRowValue, TableColumnSortComparator> {
        return ChangedTableColumn(column: self) { $0.alignment = alignment }
    }

    public func defaultVisibility(_ visibility: Visibility)
        -> some TableColumnContent<TableRowValue, TableColumnSortComparator> {
        return ChangedTableColumn(column: self) { $0.visibility = visibility }
    }

    public func customizationID(_ id: String) -> some TableColumnContent<TableRowValue, TableColumnSortComparator> {
        return ChangedTableColumn(column: self) { $0.id = id }
    }

    public func disabledCustomizationBehavior(_ behavior: TableColumnCustomizationBehavior)
        -> some TableColumnContent<TableRowValue, TableColumnSortComparator> {
        return ChangedTableColumn(column: self) { $0.disabled = behavior }
    }
}
