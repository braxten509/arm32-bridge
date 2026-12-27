// Uses editor changes in place of literals when a preview is running.
//
// Used by compiler-generated design-time calls.
// Uses a Foundation lock to read and write preview values.
//
// Main parts, in order: value storage, updates, and literal lookups.

import Foundation
import os

private final class DesignValues: @unchecked Sendable {
    static let shared = DesignValues()
    private let lock = NSLock()
    private var values: [String: any Sendable] = [:]

    func apply(_ updates: [[String: any Sendable]]) {
        lock.lock()
        defer { lock.unlock() }
        for update in updates {
            values.merge(update) { _, replacement in replacement }
        }
    }

    func value<Value>(for key: String, fallback: Value) -> Value {
        lock.lock()
        defer { lock.unlock() }
        return values[key] as? Value ?? fallback
    }
}

public func __designTimeApplyIncrementalValues(_ updates: [[String: any Sendable]]) {
    DesignValues.shared.apply(updates)
}

public func __designTimeBoolean<T: ExpressibleByBooleanLiteral>(_ key: String, fallback: T) -> T {
    DesignValues.shared.value(for: key, fallback: fallback)
}

public func __designTimeFloat<T: ExpressibleByFloatLiteral>(_ key: String, fallback: T) -> T {
    DesignValues.shared.value(for: key, fallback: fallback)
}

public func __designTimeInteger<T: ExpressibleByIntegerLiteral>(_ key: String, fallback: T) -> T {
    DesignValues.shared.value(for: key, fallback: fallback)
}

public func __designTimeString<T: ExpressibleByStringLiteral>(_ key: String, fallback: T) -> T {
    DesignValues.shared.value(for: key, fallback: fallback)
}

public func __designTimeString<T: ExpressibleByExtendedGraphemeClusterLiteral>(_ key: String, fallback: T) -> T {
    DesignValues.shared.value(for: key, fallback: fallback)
}

public func __designTimeString(_ key: String, fallback: Unicode.Scalar) -> Unicode.Scalar {
    DesignValues.shared.value(for: key, fallback: fallback)
}

@_semantics("constant_evaluable")
@_transparent public func __designTimeString(_ key: String, fallback: OSLogMessage) -> OSLogMessage { fallback }

