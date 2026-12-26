// Lists of representations, and settings put on one: a condition, a file name, and who may see it.
//
// Used by the builder and by games' types.
// Uses `forms.swift`'s list, which each wrapper changes.
//
// Main parts, in order: lists, conditions, file names, and visibility.

import Foundation

public struct TupleTransferRepresentation<Item: Transferable, Value: Sendable>: TransferRepresentation {
    @usableFromInline var value: Value

    @usableFromInline
    init(_ value: Value) {
        self.value = value
    }

    public var body: some TransferRepresentation {
        return ListedForms<Item>(forms: listed)
    }

    /// The forms of every part, in order.
    private var listed: [TransferForm<Item>] {
        return Mirror(reflecting: value).children.flatMap { child -> [TransferForm<Item>] in
            guard let part = child.value as? any TransferRepresentation else { return [] }
            return anyTransferForms(of: part) as? [TransferForm<Item>] ?? []
        }
    }
}

extension TupleTransferRepresentation: TransferFormSource {
    var anyForms: Any { return listed }
}

/// For parts whose type isn't known.
private func anyTransferForms<R: TransferRepresentation>(of part: R) -> Any {
    return transferForms(of: part)
}

/// Forms worked out already.
struct ListedForms<Item: Transferable>: TransferRepresentation, TransferFormSource {
    typealias Body = Never
    let forms: [TransferForm<Item>]
    var anyForms: Any { return forms }
}

// MARK: Conditions

public struct _ConditionalTransferRepresentation<Base: TransferRepresentation>: TransferRepresentation {
    public typealias Item = Base.Item
    public typealias Body = Never
    let base: Base
    let condition: @Sendable (Base.Item) -> Bool
}

extension _ConditionalTransferRepresentation: TransferFormSource {
    var anyForms: Any {
        return transferForms(of: base).map { form -> TransferForm<Base.Item> in
            var form = form
            let (earlier, own) = (form.condition, condition)
            form.condition = { own($0) && (earlier?($0) ?? true) }
            return form
        }
    }
}

extension TransferRepresentation {
    public func exportingCondition(
        _ condition: @escaping @Sendable (Item) -> Bool
    ) -> _ConditionalTransferRepresentation<Self> {
        return _ConditionalTransferRepresentation(base: self, condition: condition)
    }

    private func changing(_ change: (inout TransferForm<Item>) -> Void) -> ListedForms<Item> {
        var forms = transferForms(of: self)
        for index in forms.indices { change(&forms[index]) }
        return ListedForms(forms: forms)
    }

    // MARK: File names

    public func suggestedFileName(_ fileName: String) -> some TransferRepresentation<Item> {
        return changing { $0.fileName = { _ in fileName } }
    }

    public func suggestedFileName(
        _ fileName: @escaping @Sendable (Item) -> String?
    ) -> some TransferRepresentation<Item> {
        return changing { $0.fileName = fileName }
    }

    // MARK: Visibility

    public func visibility(_ visibility: TransferRepresentationVisibility) -> some TransferRepresentation<Item> {
        return changing { $0.visibility = visibility }
    }
}

public struct TransferRepresentationVisibility: Sendable, Equatable {
    /// The same numbers item providers use; each one's forms are shown to those with a higher number too.
    let rawValue: Int
    public static let all = Self(rawValue: 0)
    public static let team = Self(rawValue: 1)
    @available(iOS, unavailable)
    public static let group = Self(rawValue: 2)
    public static let ownProcess = Self(rawValue: 3)

    public static func == (a: Self, b: Self) -> Bool {
        return a.rawValue == b.rawValue
    }

    func shows(_ form: Self) -> Bool {
        return form.rawValue <= rawValue
    }
}
