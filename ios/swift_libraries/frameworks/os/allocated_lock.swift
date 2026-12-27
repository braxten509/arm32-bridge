// Shares a system lock and its protected value across copies.
//
// Used by games that guard values shared between threads.
// Uses the Darwin unfair lock calls and a managed buffer.
//
// Main parts, in order: lock flags, locked state, and locks without state.

import Darwin

public struct OSAllocatedUnfairLockFlags: OptionSet {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }
    public static let adaptiveSpin = Self(rawValue: 1)

    @usableFromInline var _translatedValue: __os_unfair_lock_flags_t {
        contains(.adaptiveSpin) ? .init(rawValue: 0x00040000) : .init(rawValue: 0)
    }
}

@frozen public struct OSAllocatedUnfairLock<State>: @unchecked Sendable {
    @_alwaysEmitIntoClient let __lock: ManagedBuffer<State, os_unfair_lock>

    @_alwaysEmitIntoClient public init(uncheckedState initialState: State) {
        __lock = ManagedBuffer<State, os_unfair_lock>.create(minimumCapacity: 1) { storage in
            storage.withUnsafeMutablePointerToElements { $0.initialize(to: os_unfair_lock()) }
            return initialState
        }
    }

    @frozen public enum Ownership: Hashable, Sendable {
        case owner, notOwner
    }

    @_alwaysEmitIntoClient public func withLockUnchecked<Result>(
        _ body: (inout State) throws -> Result
    ) rethrows -> Result {
        try __lock.withUnsafeMutablePointers { state, lock in
            os_unfair_lock_lock(lock)
            defer { os_unfair_lock_unlock(lock) }
            return try body(&state.pointee)
        }
    }

    @_alwaysEmitIntoClient public func withLockUnchecked<Result>(
        flags: OSAllocatedUnfairLockFlags, _ body: (inout State) throws -> Result
    ) rethrows -> Result {
        try __lock.withUnsafeMutablePointers { state, lock in
            takeAllocatedLock(lock, flags: flags)
            defer { os_unfair_lock_unlock(lock) }
            return try body(&state.pointee)
        }
    }

    @_alwaysEmitIntoClient public func withLock<Result: Sendable>(
        _ body: @Sendable (inout State) throws -> Result
    ) rethrows -> Result {
        try withLockUnchecked(body)
    }

    @_alwaysEmitIntoClient public func withLock<Result: Sendable>(
        flags: OSAllocatedUnfairLockFlags, _ body: @Sendable (inout State) throws -> Result
    ) rethrows -> Result {
        try withLockUnchecked(flags: flags, body)
    }

    @_alwaysEmitIntoClient public func withLockIfAvailableUnchecked<Result>(
        _ body: (inout State) throws -> Result
    ) rethrows -> Result? {
        try __lock.withUnsafeMutablePointers { state, lock in
            guard os_unfair_lock_trylock(lock) else { return nil }
            defer { os_unfair_lock_unlock(lock) }
            return try body(&state.pointee)
        }
    }

    @_alwaysEmitIntoClient public func withLockIfAvailable<Result: Sendable>(
        _ body: @Sendable (inout State) throws -> Result
    ) rethrows -> Result? {
        try withLockIfAvailableUnchecked(body)
    }

    @_alwaysEmitIntoClient public func precondition(_ condition: Ownership) {
        __lock.withUnsafeMutablePointerToElements { lock in
            switch condition {
            case .owner: os_unfair_lock_assert_owner(lock)
            case .notOwner: os_unfair_lock_assert_not_owner(lock)
            }
        }
    }
}

@_alwaysEmitIntoClient func takeAllocatedLock(
    _ lock: UnsafeMutablePointer<os_unfair_lock>, flags: OSAllocatedUnfairLockFlags
) {
    if flags.isEmpty {
        os_unfair_lock_lock(lock)
    } else {
        os_unfair_lock_lock_with_flags(lock, flags._translatedValue)
    }
}

extension OSAllocatedUnfairLock where State: Sendable {
    @_alwaysEmitIntoClient public init(initialState: State) { self.init(uncheckedState: initialState) }
}

extension OSAllocatedUnfairLock where State == () {
    @_alwaysEmitIntoClient public init() { self.init(uncheckedState: ()) }

    @_alwaysEmitIntoClient public func withLockUnchecked<Result>(_ body: () throws -> Result) rethrows -> Result {
        try withLockUnchecked { _ in try body() }
    }

    @_alwaysEmitIntoClient public func withLockUnchecked<Result>(
        flags: OSAllocatedUnfairLockFlags, _ body: () throws -> Result
    ) rethrows -> Result {
        try withLockUnchecked(flags: flags) { _ in try body() }
    }

    @_alwaysEmitIntoClient public func withLock<Result: Sendable>(
        _ body: @Sendable () throws -> Result
    ) rethrows -> Result {
        try withLock { _ in try body() }
    }

    @_alwaysEmitIntoClient public func withLock<Result: Sendable>(
        flags: OSAllocatedUnfairLockFlags, _ body: @Sendable () throws -> Result
    ) rethrows -> Result {
        try withLock(flags: flags) { _ in try body() }
    }

    @_alwaysEmitIntoClient public func withLockIfAvailableUnchecked<Result>(
        _ body: () throws -> Result
    ) rethrows -> Result? {
        try withLockIfAvailableUnchecked { _ in try body() }
    }

    @_alwaysEmitIntoClient public func withLockIfAvailable<Result: Sendable>(
        _ body: @Sendable () throws -> Result
    ) rethrows -> Result? {
        try withLockIfAvailable { _ in try body() }
    }

    @_alwaysEmitIntoClient @_unavailableFromAsync public func lock() {
        __lock.withUnsafeMutablePointerToElements { os_unfair_lock_lock($0) }
    }

    @_alwaysEmitIntoClient @_unavailableFromAsync public func lock(flags: OSAllocatedUnfairLockFlags) {
        __lock.withUnsafeMutablePointerToElements { takeAllocatedLock($0, flags: flags) }
    }

    @_alwaysEmitIntoClient @_unavailableFromAsync public func lockIfAvailable() -> Bool {
        __lock.withUnsafeMutablePointerToElements { os_unfair_lock_trylock($0) }
    }

    @_alwaysEmitIntoClient @_unavailableFromAsync public func unlock() {
        __lock.withUnsafeMutablePointerToElements { os_unfair_lock_unlock($0) }
    }
}
