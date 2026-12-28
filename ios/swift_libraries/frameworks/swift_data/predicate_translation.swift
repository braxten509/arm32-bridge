// Turns a Swift predicate over models into a predicate the store searches by, where that is sure to agree.
//
// Used by context_fetching.swift; what it can't turn is evaluated on the models themselves.
// Uses the public expression types of Foundation's `Predicate` and model_shapes.swift.
//
// Main parts, in order: the translation, what is refused, values and key paths, conditions, and text and list
// searches.

import Foundation
import CoreData

struct PredicateTranslation {
    let context: ModelContext
    /// The model each of the predicate's variables stands for, and the way to it from the searched one.
    var variables: [PredicateExpressions.VariableID: (shape: ModelShape, path: [String])]

    static func translate<T: PersistentModel>(
        _ predicate: Predicate<T>, shape: ModelShape, context: ModelContext
    ) -> NSPredicate? {
        let translation = PredicateTranslation(context: context, variables: [predicate.variable.key: (shape, [])])
        return translation.condition(predicate.expression)
    }

    /// The type of a fixed value that a search of the store may not hold at all: an enum, as Apple's refuses.
    static func refusedType(in expression: Any) -> Any.Type? {
        if let holder = expression as? any StoreValue {
            guard let value = ValueConversion.flattened(holder.storeValue) else { return nil }
            let items = value as? [Any] ?? (value as? Set<AnyHashable>).map { $0.map(\.base) } ?? [value]
            return items.lazy.map { Swift.type(of: $0) }.first { TypeFields.isEnum($0) }
        }
        return Mirror(reflecting: expression).children.lazy.compactMap { refusedType(in: $0.value) }.first
    }

    func condition(_ expression: Any) -> NSPredicate? {
        if let condition = expression as? any StoreCondition { return condition.storePredicate(self) }
        // A Boolean property by itself.
        if let path = path(expression), case .flag = path.property.kind {
            return NSPredicate(format: "%K == YES", argumentArray: [path.text])
        }
        return nil
    }

    /// The attribute or relationship an expression names, through relationships to one.
    func path(_ expression: Any) -> (text: String, property: ModelProperty)? {
        (expression as? any StorePath)?.storePath(self)
    }

    /// A fixed value of the predicate, as the store compares it with a property.
    func constant(_ expression: Any, for property: ModelProperty) -> Any? {
        guard let holder = expression as? any StoreValue else { return nil }
        guard let value = ValueConversion.flattened(holder.storeValue) else { return NSNull() }
        if let model = value as? any PersistentModel {
            let storage = model.storage
            return storage.context === context ? storage.object : nil
        }
        // An attribute of bytes can't be compared by the store.
        guard property.kind.isComparable else { return nil }
        return ValueConversion.stored(value, property.kind)
    }

    /// Both sides of a comparison: a property and a fixed value, in either order.
    func sides(_ left: Any, _ right: Any) -> (text: String, value: Any, swapped: Bool)? {
        for (first, second, swapped) in [(left, right, false), (right, left, true)] {
            if let path = path(first), path.property.kind.isComparable || path.property.kind.isRelationship,
               path.property.columns.isEmpty, let value = constant(second, for: path.property) {
                return (path.text, value, swapped)
            }
        }
        return nil
    }
}

protocol StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate?
}

protocol StorePath {
    func storePath(_ translation: PredicateTranslation) -> (text: String, property: ModelProperty)?
}

protocol StoreValue {
    var storeValue: Any? { get }
}

/// A variable or a chain of key paths that ends at a model.
protocol StoreModelPath {
    func modelPath(_ translation: PredicateTranslation) -> (shape: ModelShape, path: [String])?
}

extension PredicateExpressions.Value: StoreValue {
    var storeValue: Any? { value }
}

extension PredicateExpressions.NilLiteral: StoreValue {
    var storeValue: Any? { nil }
}

extension PredicateExpressions.Value: StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate? {
        (value as? Bool).map { NSPredicate(value: $0) }
    }
}

extension PredicateExpressions.Variable: StoreModelPath {
    func modelPath(_ translation: PredicateTranslation) -> (shape: ModelShape, path: [String])? {
        translation.variables[key]
    }
}

extension PredicateExpressions.KeyPath: StorePath {
    func storePath(_ translation: PredicateTranslation) -> (text: String, property: ModelProperty)? {
        guard let root = (root as? any StoreModelPath)?.modelPath(translation),
              let name = root.shape.name(of: keyPath), let property = root.shape.property(named: name),
              !property.isTransient
        else { return nil }
        return ((root.path + [name]).joined(separator: "."), property)
    }
}

extension PredicateExpressions.KeyPath: StoreModelPath {
    func modelPath(_ translation: PredicateTranslation) -> (shape: ModelShape, path: [String])? {
        guard let found = storePath(translation), case .toOne(let target) = found.property.kind else { return nil }
        return (ModelShape.of(target), found.text.split(separator: ".").map(String.init))
    }
}

/// `$0.folder?.name`: the name behind a relationship that may be empty.
extension PredicateExpressions.OptionalFlatMap: StorePath {
    func storePath(_ translation: PredicateTranslation) -> (text: String, property: ModelProperty)? {
        guard let outer = (wrapped as? any StoreModelPath)?.modelPath(translation) else { return nil }
        var inner = translation
        inner.variables[variable.key] = outer
        return inner.path(transform)
    }
}

extension PredicateExpressions.Conjunction: StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate? {
        guard let left = translation.condition(lhs), let right = translation.condition(rhs) else { return nil }
        return NSCompoundPredicate(andPredicateWithSubpredicates: [left, right])
    }
}

extension PredicateExpressions.Disjunction: StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate? {
        guard let left = translation.condition(lhs), let right = translation.condition(rhs) else { return nil }
        return NSCompoundPredicate(orPredicateWithSubpredicates: [left, right])
    }
}

extension PredicateExpressions.Negation: StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate? {
        translation.condition(wrapped).map { NSCompoundPredicate(notPredicateWithSubpredicate: $0) }
    }
}

extension PredicateExpressions.Equal: StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate? {
        translation.sides(lhs, rhs).map { NSPredicate(format: "%K == %@", argumentArray: [$0.text, $0.value]) }
    }
}

extension PredicateExpressions.NotEqual: StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate? {
        translation.sides(lhs, rhs).map { NSPredicate(format: "%K != %@", argumentArray: [$0.text, $0.value]) }
    }
}

extension PredicateExpressions.Comparison: StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate? {
        let forward: String
        let turned: String
        switch op {
        case .lessThan: (forward, turned) = ("<", ">")
        case .lessThanOrEqual: (forward, turned) = ("<=", ">=")
        case .greaterThan: (forward, turned) = (">", "<")
        case .greaterThanOrEqual: (forward, turned) = (">=", "<=")
        @unknown default: return nil
        }
        if let counted = translation.counted(lhs, rhs) {
            return NSPredicate(format: "%K \(forward) %@", argumentArray: [counted.text, counted.number])
        }
        if let counted = translation.counted(rhs, lhs) {
            return NSPredicate(format: "%K \(turned) %@", argumentArray: [counted.text, counted.number])
        }
        // Swift's order of an optional with nothing in it is not the store's.
        guard let sides = translation.sides(lhs, rhs), !(sides.value is NSNull) else { return nil }
        let sign = sides.swapped ? turned : forward
        return NSPredicate(format: "%K \(sign) %@", argumentArray: [sides.text, sides.value])
    }
}

/// `$0.title.count`.
protocol StoreTextCount {
    func countedText(_ translation: PredicateTranslation) -> String?
}

extension PredicateExpressions.KeyPath: StoreTextCount {
    func countedText(_ translation: PredicateTranslation) -> String? {
        guard (keyPath as AnyKeyPath) == (\String.count as AnyKeyPath), let found = translation.path(root),
              case .text = found.property.kind
        else { return nil }
        return found.text
    }
}

extension PredicateTranslation {
    /// A text's count set against a number. Apple's leaves the count out and has the store compare the text
    /// itself, which takes the number as a text: every title that starts with a letter is "more than 3".
    func counted(_ count: Any, _ other: Any) -> (text: String, number: String)? {
        guard let text = (count as? any StoreTextCount)?.countedText(self),
              let number = (other as? any StoreValue)?.storeValue as? Int
        else { return nil }
        return (text, String(number))
    }
}

/// `wanted.contains($0.title)`.
extension PredicateExpressions.SequenceContains: StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate? {
        guard let path = translation.path(element), path.property.kind.isComparable, path.property.columns.isEmpty,
              let list = (sequence as? any StoreValue)?.storeValue as? any Sequence
        else { return nil }
        var values: [Any] = []
        for item in list {
            guard let value = ValueConversion.stored(item, path.property.kind) else { return nil }
            values.append(value)
        }
        return NSPredicate(format: "%K IN %@", argumentArray: [path.text, values])
    }
}

extension PredicateTranslation {
    /// A search for one text inside a property's text.
    func text(_ root: Any, _ operation: String, _ other: Any) -> NSPredicate? {
        guard let found = path(root), case .text = found.property.kind,
              let wanted = (other as? any StoreValue)?.storeValue.flatMap(ValueConversion.flattened),
              let text = wanted as? any StringProtocol
        else { return nil }
        let needle = String(text)
        // Every text holds the empty one in the store's eyes and none does in Swift's.
        if needle.isEmpty { return nil }
        return NSPredicate(format: "%K \(operation) %@", argumentArray: [found.text, needle])
    }
}

extension PredicateExpressions.CollectionContainsCollection: StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate? {
        translation.text(base, "CONTAINS", other)
    }
}

extension PredicateExpressions.SequenceStartsWith: StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate? {
        translation.text(base, "BEGINSWITH", prefix)
    }
}

extension PredicateExpressions.StringLocalizedStandardContains: StoreCondition {
    func storePredicate(_ translation: PredicateTranslation) -> NSPredicate? {
        translation.text(root, "CONTAINS[cdl]", other)
    }
}
