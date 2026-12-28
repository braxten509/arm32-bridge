// The Shazam library of an iPhone that keeps none, and what Swift adds to a media item.
//
// Used by programs that save what they recognized and read a recognized song's details.
// Uses our ShazamKit's `SHMediaItem` and MusicKit's `Song`, which no catalog can give here.
//
// Main parts, in order: the library, the item's ranges and songs, the content types.

import Foundation
import MusicKit
import ObjectiveC
import Observation
import UniformTypeIdentifiers

public final class SHLibrary: @unchecked Sendable {
    public static let `default` = SHLibrary()

    private let registrar = ObservationRegistrar()

    private init() {}

    @MainActor public final var items: [SHMediaItem] {
        registrar.access(self, keyPath: \.items)
        return []
    }

    // `SHErrorCodeMediaLibrarySyncFailed`, as `SHMediaLibrary` answers.
    private var unavailable: NSError { return NSError(domain: SHErrorDomain, code: 400) }

    public final func addItems(_ items: [SHMediaItem]) async throws {
        throw unavailable
    }

    public final func removeItems(_ items: [SHMediaItem]) async throws {
        throw unavailable
    }

    // Trying again changes nothing: there is no account to sync with.
    public final func addItems(
        _ items: [SHMediaItem], shouldRetry: Bool, retryDelayInterval: Duration
    ) async throws {
        throw unavailable
    }

    // Nothing can be added, so every question about what was saved has no items to answer with.
    public final func items<Identifiers>(identifiedBy identifiers: Identifiers) async throws -> [SHMediaItem]
    where Identifiers: Collection, Identifiers.Element == UUID {
        return []
    }

    public final func items(queriedBy query: SHLibrary.Query) async throws -> [SHMediaItem] {
        return []
    }
}

extension SHLibrary {
    public struct Query: Hashable, Sendable {
        private struct Order: Hashable, @unchecked Sendable {
            let path: AnyKeyPath
            let direction: SortOrder
        }

        private let identifiers: [UUID]?
        private var orders: [Order] = []

        public static func allItems<Identifiers>(identifiedBy identifiers: Identifiers) -> SHLibrary.Query
        where Identifiers: Collection, Identifiers.Element == UUID {
            return Query(identifiers: Array(identifiers))
        }

        public func sorted<Value>(
            by path: any KeyPath<SHMediaItem, Value> & Sendable, _ order: SortOrder
        ) -> SHLibrary.Query where Value: Comparable {
            return ordered(by: path, order)
        }

        public func sorted<Value>(
            by path: any KeyPath<SHMediaItem, Value?> & Sendable, _ order: SortOrder
        ) -> SHLibrary.Query where Value: Comparable {
            return ordered(by: path, order)
        }

        private func ordered(by path: AnyKeyPath, _ order: SortOrder) -> SHLibrary.Query {
            var made = self
            made.orders.append(Order(path: path, direction: order))
            return made
        }
    }
}

extension SHLibrary: Observable {}

@objc private protocol ItemValues {
    @objc(gamebridgeProperties) func held() -> NSDictionary?
}

// The values under which the ranges are kept as Swift ranges, before they are turned over.
extension SHMediaItemProperty {
    public static let timeRanges = SHMediaItemProperty(rawValue: "sh_swiftTimeRanges")
    public static let frequencySkewRanges = SHMediaItemProperty(rawValue: "sh_swiftFrequencySkewRanges")
}

private var identifierKey: UInt8 = 0
private let identifierLock = NSLock()

extension SHMediaItem {
    public var songs: [Song] { return [] }

    public func songs() async throws -> [Song] {
        // An item without a catalog identifier has no song; any other would have to be asked for.
        if appleMusicID == nil { return [] }
        throw MusicTokenRequestError.permissionDenied
    }

    @_alwaysEmitIntoClient public convenience init(properties: [SHMediaItemProperty: Any]) {
        var given = properties
        let pairs: [(SHMediaItemProperty, SHMediaItemProperty)] = [
            (.timeRanges, .__timeRanges), (.frequencySkewRanges, .__frequencySkewRanges),
        ]
        for (swiftKey, key) in pairs {
            guard let value = given.removeValue(forKey: swiftKey) else { continue }
            if let ranges = value as? [Range<TimeInterval>] {
                given[key] = ranges.map { __SHRange(lowerBound: $0.lowerBound, upperBound: $0.upperBound) }
            } else if let ranges = value as? [Range<Float>] {
                given[key] = ranges.map {
                    __SHRange(lowerBound: Double($0.lowerBound), upperBound: Double($0.upperBound))
                }
            } else {
                given[key] = value
            }
        }
        self.init(__properties: given)
    }

    public var properties: [SHMediaItemProperty: Any] {
        let held = unsafeBitCast(self, to: ItemValues.self).held() as? [String: Any] ?? [:]
        var made: [SHMediaItemProperty: Any] = [:]
        for (name, value) in held { made[SHMediaItemProperty(rawValue: name)] = value }
        // The ranges are given back as Swift's own, as they were handed in.
        if made.removeValue(forKey: .__timeRanges) != nil { made[.timeRanges] = timeRanges }
        if made.removeValue(forKey: .__frequencySkewRanges) != nil {
            made[.frequencySkewRanges] = frequencySkewRanges
        }
        return made
    }

    public var frequencySkewRanges: [Range<Float>] {
        return __frequencySkewRanges.compactMap { range in
            let (low, high) = (Float(range.lowerBound), Float(range.upperBound))
            return low <= high ? low..<high : nil
        }
    }

    public var timeRanges: [Range<TimeInterval>] {
        return __timeRanges.compactMap { range in
            range.lowerBound <= range.upperBound ? range.lowerBound..<range.upperBound : nil
        }
    }
}

extension SHMediaItem: Identifiable {
    public var id: UUID {
        identifierLock.lock()
        defer { identifierLock.unlock() }
        if let known = objc_getAssociatedObject(self, &identifierKey) as? NSUUID {
            return known as UUID
        }
        let made = NSUUID()
        objc_setAssociatedObject(self, &identifierKey, made, .OBJC_ASSOCIATION_RETAIN)
        return made as UUID
    }
}

extension UTType {
    public static var shazamSignature: UTType {
        return UTType(importedAs: "com.apple.shazamkit.shazamsignature")
    }

    public static var shazamCustomCatalog: UTType {
        return UTType(importedAs: "com.apple.shazamkit.customcatalog")
    }
}
