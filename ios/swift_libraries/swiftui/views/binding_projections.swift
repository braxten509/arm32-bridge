// Projects a binding into another value or an element of a collection.
//
// Used by editable lists and views that work with optional values.
// Uses the original location so reads, writes, and changes reach its owner.
//
// Main parts, in order: projection storage, conversions, and collection bindings.

private final class ValueProjection<Original, Value>: AnyLocation<Value> {
    let original: AnyLocation<Original>
    let forward: (Original) -> Value
    let back: (Value, Original) -> Original

    init(
        _ original: AnyLocation<Original>, _ forward: @escaping (Original) -> Value,
        _ back: @escaping (Value, Original) -> Original
    ) {
        self.original = original
        self.forward = forward
        self.back = back
    }

    override func read() -> Value { return forward(original.read()) }
    override func watch(_ node: Node) { original.watch(node) }

    override func write(_ value: Value, _ transaction: Transaction) {
        original.write(back(value, original.read()), transaction)
    }
}

extension Binding {
    public init<Original>(_ base: Binding<Original>) where Value == Original? {
        self.init(location: ValueProjection(base.location, { Optional.some($0) }, { $0 ?? $1 }), value: base._value)
        transaction = base.transaction
    }

    public init?(_ base: Binding<Value?>) {
        guard let value = base.wrappedValue else { return nil }
        self.init(location: ValueProjection(base.location, { $0 ?? value }, { newValue, _ in newValue }), value: value)
        transaction = base.transaction
    }

    public init<Original: Hashable>(_ base: Binding<Original>) where Value == AnyHashable {
        self.init(
            location: ValueProjection(base.location, AnyHashable.init, { $0.base as? Original ?? $1 }),
            value: AnyHashable(base._value))
        transaction = base.transaction
    }
}

extension Binding: @unchecked Sendable where Value: Sendable {}

extension Binding: Identifiable where Value: Identifiable {
    public var id: Value.ID { return wrappedValue.id }
}

extension Binding: Sequence where Value: MutableCollection {}

extension Binding: Collection where Value: MutableCollection {
    public typealias Index = Value.Index
    public typealias Element = Binding<Value.Element>
    public typealias Indices = Value.Indices

    public var startIndex: Index { return wrappedValue.startIndex }
    public var endIndex: Index { return wrappedValue.endIndex }
    public var indices: Indices { return wrappedValue.indices }

    public func index(after position: Index) -> Index { return wrappedValue.index(after: position) }
    public func formIndex(after position: inout Index) { wrappedValue.formIndex(after: &position) }

    public subscript(position: Index) -> Element {
        let location = ValueProjection(location, { $0[position] }) { value, collection in
            var collection = collection
            collection[position] = value
            return collection
        }
        return Element(location: location, value: location.read()).transaction(transaction)
    }
}

extension Binding: BidirectionalCollection where Value: MutableCollection & BidirectionalCollection {
    public func index(before position: Index) -> Index { return wrappedValue.index(before: position) }
    public func formIndex(before position: inout Index) { wrappedValue.formIndex(before: &position) }
}

extension Binding: RandomAccessCollection where Value: MutableCollection & RandomAccessCollection {
    public func index(_ position: Index, offsetBy distance: Int) -> Index {
        return wrappedValue.index(position, offsetBy: distance)
    }

    public func distance(from start: Index, to end: Index) -> Int { return wrappedValue.distance(from: start, to: end) }
}
