// What an intent or an entity says about itself to a language model: usable as a tool, or made by the model.
//
// Used by the `@AppIntent` and `@AppEntity` forms that name a trait. This phone has no such model.
// Uses nothing beside it.
//
// Main parts, in order: the traits of entities, then those of intents.

public struct AppEntityTraits: SetAlgebra, Sendable {
    public typealias Element = AppEntityTraits
    public typealias ArrayLiteralElement = AppEntityTraits

    private var bits: Int

    private init(bits: Int) { self.bits = bits }

    public init() { bits = 0 }

    public static let generable = AppEntityTraits(bits: 1)

    public func contains(_ member: AppEntityTraits) -> Bool { bits & member.bits == member.bits }

    public func union(_ other: AppEntityTraits) -> AppEntityTraits { AppEntityTraits(bits: bits | other.bits) }

    public func intersection(_ other: AppEntityTraits) -> AppEntityTraits { AppEntityTraits(bits: bits & other.bits) }

    public func symmetricDifference(_ other: AppEntityTraits) -> AppEntityTraits {
        AppEntityTraits(bits: bits ^ other.bits)
    }

    @discardableResult
    public mutating func insert(_ newMember: AppEntityTraits) -> (inserted: Bool, memberAfterInsert: AppEntityTraits) {
        let absent = !contains(newMember)
        bits |= newMember.bits
        return (absent, newMember)
    }

    @discardableResult
    public mutating func remove(_ member: AppEntityTraits) -> AppEntityTraits? {
        let held = intersection(member)
        bits &= ~member.bits
        return held.bits == 0 ? nil : held
    }

    @discardableResult
    public mutating func update(with newMember: AppEntityTraits) -> AppEntityTraits? {
        let held = intersection(newMember)
        bits |= newMember.bits
        return held.bits == 0 ? nil : held
    }

    public mutating func formUnion(_ other: AppEntityTraits) { bits |= other.bits }

    public mutating func formIntersection(_ other: AppEntityTraits) { bits &= other.bits }

    public mutating func formSymmetricDifference(_ other: AppEntityTraits) { bits ^= other.bits }

    public static func == (a: AppEntityTraits, b: AppEntityTraits) -> Bool { a.bits == b.bits }
}

public struct AppIntentTraits: SetAlgebra, Sendable {
    public typealias Element = AppIntentTraits
    public typealias ArrayLiteralElement = AppIntentTraits

    private var bits: Int

    private init(bits: Int) { self.bits = bits }

    public init() { bits = 0 }

    public static let tool = AppIntentTraits(bits: 1)

    public func contains(_ member: AppIntentTraits) -> Bool { bits & member.bits == member.bits }

    public func union(_ other: AppIntentTraits) -> AppIntentTraits { AppIntentTraits(bits: bits | other.bits) }

    public func intersection(_ other: AppIntentTraits) -> AppIntentTraits { AppIntentTraits(bits: bits & other.bits) }

    public func symmetricDifference(_ other: AppIntentTraits) -> AppIntentTraits {
        AppIntentTraits(bits: bits ^ other.bits)
    }

    @discardableResult
    public mutating func insert(_ newMember: AppIntentTraits) -> (inserted: Bool, memberAfterInsert: AppIntentTraits) {
        let absent = !contains(newMember)
        bits |= newMember.bits
        return (absent, newMember)
    }

    @discardableResult
    public mutating func remove(_ member: AppIntentTraits) -> AppIntentTraits? {
        let held = intersection(member)
        bits &= ~member.bits
        return held.bits == 0 ? nil : held
    }

    @discardableResult
    public mutating func update(with newMember: AppIntentTraits) -> AppIntentTraits? {
        let held = intersection(newMember)
        bits |= newMember.bits
        return held.bits == 0 ? nil : held
    }

    public mutating func formUnion(_ other: AppIntentTraits) { bits |= other.bits }

    public mutating func formIntersection(_ other: AppIntentTraits) { bits &= other.bits }

    public mutating func formSymmetricDifference(_ other: AppIntentTraits) { bits ^= other.bits }

    public static func == (a: AppIntentTraits, b: AppIntentTraits) -> Bool { a.bits == b.bits }
}
