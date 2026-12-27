// The typed names of an asset's properties and the async calls that load them.
//
// Used by games that ask a video or sound file for its length, tracks and size.
// Uses the objects' key value loading methods.
//
// Main parts, in order: the property names, their status, loading one or several, and older entry points.

@_exported import AVFoundation
import Foundation

public class AVAnyAsyncProperty: CustomStringConvertible, @unchecked Sendable {
    fileprivate init() {}

    public var description: String { "AVAnyAsyncProperty" }
}

public class AVPartialAsyncProperty<Root>: AVAnyAsyncProperty {
    @usableFromInline
    final internal let key: String

    @usableFromInline
    internal var usableFromInlineKey: String { key }

    fileprivate init(key: String) {
        self.key = key
        super.init()
    }

    @usableFromInline
    final internal var keyFromDescription: String {
        guard let last = description.split(separator: Character(".")).last else {
            fatalError("Could not extract property name from async property description (\(description))")
        }
        return String(last)
    }

    @usableFromInline
    final internal var backDeployedKey: String { key }

    public override var description: String { "\(type(of: self)).\(key)" }
}

public class AVAsyncProperty<Root, Value>: AVPartialAsyncProperty<Root> {
    let read: (AnyObject) -> Value?

    init(_ key: String, _ read: @escaping (AnyObject) -> Value?) {
        self.read = read
        super.init(key: key)
    }
}

extension AVAsyncProperty {
    @frozen public enum Status {
        case notYetLoaded
        case loading
        case loaded(Value)
        case failed(NSError)
    }
}

extension AVAsyncProperty.Status: Equatable where Value: Equatable {
    public static func == (lhs: AVAsyncProperty<Root, Value>.Status, rhs: AVAsyncProperty<Root, Value>.Status) -> Bool {
        switch (lhs, rhs) {
        case (.notYetLoaded, .notYetLoaded), (.loading, .loading): return true
        case (.loaded(let left), .loaded(let right)): return left == right
        case (.failed(let left), .failed(let right)): return left == right
        default: return false
        }
    }
}

extension AVAsyncProperty.Status: Sendable where Value: Sendable {}

extension AVAsyncProperty.Status: CustomStringConvertible {
    public var description: String {
        switch self {
        case .notYetLoaded: return "Not yet loaded"
        case .loading: return "Loading"
        case .loaded(let value): return "Loaded(\(value))"
        case .failed(let error): return "Failed(\(error))"
        }
    }
}

extension AVAsynchronousKeyValueLoading {
    public func status<T>(of property: AVAsyncProperty<Self, T>) -> AVAsyncProperty<Self, T>.Status {
        var error: NSError?
        switch statusOfValue(forKey: property.key, error: &error) {
        case .loaded:
            guard let value = property.read(self as AnyObject) else {
                return .failed(NSError(domain: AVFoundationErrorDomain, code: AVError.Code.unknown.rawValue))
            }
            return .loaded(value)
        case .loading:
            return .loading
        case .failed:
            return .failed(error ?? NSError(domain: AVFoundationErrorDomain, code: AVError.Code.unknown.rawValue))
        case .cancelled:
            return .failed(NSError(domain: NSCocoaErrorDomain, code: NSUserCancelledError))
        default:
            return .notYetLoaded
        }
    }

    @usableFromInline
    internal func value<T>(of loadedProperty: AVAsyncProperty<Self, T>) throws -> T {
        let status = status(of: loadedProperty)
        switch status {
        case .loaded(let value):
            return value
        case .failed(let error):
            throw error
        default:
            fatalError("Unexpected status (\(status))")
        }
    }

    public func load<T>(
        _ property: AVAsyncProperty<Self, T>, isolation: isolated (any Actor)? = #isolation
    ) async throws -> T {
        await loadValues(forKeys: [property.key])
        return try value(of: property)
    }

    public func load<A, B, each C>(
        _ firstProperty: AVAsyncProperty<Self, A>, _ secondProperty: AVAsyncProperty<Self, B>,
        _ properties: repeat AVAsyncProperty<Self, each C>, isolation: isolated (any Actor)? = #isolation
    ) async throws -> (A, B, repeat each C) {
        var keys: [String] = [firstProperty.key, secondProperty.key]
        for property in repeat each properties {
            keys.append(property.key)
        }
        await loadValues(forKeys: keys)
        let first = try value(of: firstProperty)
        let second = try value(of: secondProperty)
        return (first, second, repeat try value(of: each properties))
    }
}

extension AVAsynchronousKeyValueLoading {
    @usableFromInline
    @_silgen_name("$sSo29AVAsynchronousKeyValueLoadingP12AVFoundationE4loadyqd__AC15AVAsyncPropertyCyxqd__GYaKlF")
    internal func __loadForABI<T>(_ property: AVAsyncProperty<Self, T>) async throws -> T {
        await loadValues(forKeys: [property.key])
        return try value(of: property)
    }
}
