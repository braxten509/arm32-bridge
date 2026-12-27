// What goes along with one change of state: how it moves, and anything a program adds.
//
// Used by `State` and `Binding` when they are written, and by `Updates`, which carries the changes out.
//
// Main parts, in order: keys, `Transaction`, when an animation counts as done, and `withAnimation`.

public protocol TransactionKey {
    associatedtype Value
    static var defaultValue: Value { get }
    static func _valuesEqual(_ first: Value, _ second: Value) -> Bool
}

extension TransactionKey {
    public static func _valuesEqual(_ first: Value, _ second: Value) -> Bool { return isSame(first, second) }
}

extension TransactionKey where Value: Equatable {
    public static func _valuesEqual(_ first: Value, _ second: Value) -> Bool { return first == second }
}

@usableFromInline
@frozen
package struct PropertyList: CustomStringConvertible {
    package var data: AnyObject? { return elements }
    package var isEmpty: Bool { return elements == nil }
    package func isIdentical(to other: PropertyList) -> Bool { return elements === other.elements }

    @usableFromInline
    package var description: String { return elements?.description ?? "[]" }
    @usableFromInline
    internal var elements: Element?

    @inlinable
    package init() { elements = nil }

    /// One kept value and those kept before it.
    @usableFromInline
    package class Element: CustomStringConvertible {
        @usableFromInline
        package var description: String {
            var kept: [String] = []
            var next: Element? = self
            var seen: Set<ObjectIdentifier> = []
            while let element = next {
                if seen.insert(element.key).inserted {
                    kept.append(String(describing: element.value))
                }
                next = element.before
            }
            return "[" + kept.joined(separator: ", ") + "]"
        }
        fileprivate let key: ObjectIdentifier
        fileprivate let value: Any
        fileprivate let before: Element?
        fileprivate init(_ key: ObjectIdentifier, _ value: Any, _ before: Element?) {
            (self.key, self.value, self.before) = (key, value, before)
        }
    }

    fileprivate func value(_ key: ObjectIdentifier) -> Any? {
        var element = elements
        while let known = element {
            if known.key == key { return known.value }
            element = known.before
        }
        return nil
    }

    fileprivate mutating func set(_ key: ObjectIdentifier, _ value: Any) {
        elements = Element(key, value, elements)
    }
}

extension PropertyList {
    @usableFromInline
    package final class Tracker: @unchecked Sendable {
        private var current = PropertyList()

        func update(_ next: PropertyList) -> Bool {
            guard !current.isIdentical(to: next) else { return false }
            current = next
            return true
        }
    }
}

@frozen
public struct Transaction {
    /// The one that `withAnimation` or `withTransaction` runs its work in.
    static var current: Transaction?

    @usableFromInline
    package var plist: PropertyList

    @inlinable
    public init() { plist = PropertyList() }
    @inlinable
    package init(plist: PropertyList) { self.plist = plist }
    @inlinable
    package var isEmpty: Bool { return plist.elements == nil }

    public init(animation: Animation?) {
        self.init()
        self.animation = animation
    }

    public subscript<Key: TransactionKey>(key: Key.Type) -> Key.Value {
        get { return (plist.value(ObjectIdentifier(key)) as? Kept<Key.Value>)?.value ?? Key.defaultValue }
        set { plist.set(ObjectIdentifier(key), Kept(value: newValue)) }
    }

    /// Whether both were made in one go, or hold nothing.
    func isSame(as other: Transaction) -> Bool { return plist.elements === other.plist.elements }

    func merging(_ other: Transaction) -> Transaction {
        var both = self
        both.merge(other)
        return both
    }

    /// Runs `work`, whose changes this goes along with.
    func run(_ work: () -> Void) {
        let before = Transaction.current
        Transaction.current = self
        work()
        Transaction.current = before
    }

    /// Takes over everything `other` holds.
    mutating func merge(_ other: Transaction) {
        var (element, all): (PropertyList.Element?, [PropertyList.Element]) = (other.plist.elements, [])
        while let known = element {
            all.append(known)
            element = known.before
        }
        all.reversed().forEach { plist.set($0.key, $0.value) }
    }
}

private struct AnimationKey: TransactionKey { static let defaultValue: Animation? = nil }
private struct StillKey: TransactionKey { static let defaultValue = false }
private struct ContinuousKey: TransactionKey { static let defaultValue = false }
private struct VelocityKey: TransactionKey { static let defaultValue = false }
private struct WaitingKey: TransactionKey { static let defaultValue: [Waiting] = [] }

/// Work that waits for the end of the movements a change started.
struct Completion {
    let criteria: AnimationCompletionCriteria
    let run: () -> Void
}

public struct AnimationCompletionCriteria: Hashable {
    fileprivate let isWaitingForRest: Bool
    /// When the movement is as good as over, though a spring may still creep.
    public static let logicallyComplete = AnimationCompletionCriteria(isWaitingForRest: false)
    /// When nothing moves any more.
    public static let removed = AnimationCompletionCriteria(isWaitingForRest: true)
}

extension Transaction {
    /// The change that is being made now, or an empty one.
    static var now: Transaction { return current ?? Transaction() }

    public var animation: Animation? {
        get { return self[AnimationKey.self] }
        set { self[AnimationKey.self] = newValue }
    }
    public var disablesAnimations: Bool {
        get { return self[StillKey.self] }
        set { self[StillKey.self] = newValue }
    }
    public var isContinuous: Bool {
        get { return self[ContinuousKey.self] }
        set { self[ContinuousKey.self] = newValue }
    }
    public var tracksVelocity: Bool {
        get { return self[VelocityKey.self] }
        set { self[VelocityKey.self] = newValue }
    }

    public mutating func addAnimationCompletion(
        criteria: AnimationCompletionCriteria = .logicallyComplete, _ completion: @escaping () -> Void
    ) { waiting.append(Waiting(Completion(criteria: criteria, run: completion))) }

    var waiting: [Waiting] {
        get { return self[WaitingKey.self] }
        set { self[WaitingKey.self] = newValue }
    }
}

public func withTransaction<Result>(_ transaction: Transaction, _ body: () throws -> Result) rethrows -> Result {
    Updates.settle()
    let before = Transaction.current
    // One inside another keeps what it doesn't say itself.
    Transaction.current = before?.merging(transaction) ?? transaction
    defer {
        Transaction.current = before
        Updates.settle()
        // Whoever waits is told now if nothing changed.
        transaction.waiting.forEach { $0.leave() }
    }
    return try body()
}

public func withTransaction<Result, Value>(
    _ keyPath: WritableKeyPath<Transaction, Value>, _ value: Value, _ body: () throws -> Result
) rethrows -> Result {
    var transaction = Transaction()
    transaction[keyPath: keyPath] = value
    return try withTransaction(transaction, body)
}

public func withAnimation<Result>(
    _ animation: Animation? = .default, _ body: () throws -> Result
) rethrows -> Result { return try withTransaction(Transaction(animation: animation), body) }

public func withAnimation<Result>(
    _ animation: Animation? = .default, completionCriteria: AnimationCompletionCriteria = .logicallyComplete,
    _ body: () throws -> Result, completion: @escaping () -> Void
) rethrows -> Result {
    var transaction = Transaction(animation: animation)
    transaction.addAnimationCompletion(criteria: completionCriteria, completion)
    return try withTransaction(transaction, body)
}
