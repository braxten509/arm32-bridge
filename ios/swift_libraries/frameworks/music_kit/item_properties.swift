// The names by which a program asks for more about an item, and the protocol of items that have more.
//
// Used by programs that call `with(_:)`; the item files declare the named properties.
// Uses nothing but the property's name in the API.
//
// Main parts, in order: the kinds of property, the protocol, and fetching.

import Foundation

public class AnyMusicProperty: Equatable, Hashable, @unchecked Sendable {
    let name: String

    init(named name: String) { self.name = name }

    public static func == (left: AnyMusicProperty, right: AnyMusicProperty) -> Bool {
        return left === right || (type(of: left) == type(of: right) && left.name == right.name)
    }

    public func hash(into hasher: inout Hasher) { hasher.combine(name) }
}

public class PartialMusicProperty<Root>: AnyMusicProperty, @unchecked Sendable {}

public class PartialMusicAsyncProperty<Root>: PartialMusicProperty<Root>, @unchecked Sendable {}

public class MusicAttributeProperty<Root, Value>: PartialMusicProperty<Root>, CustomStringConvertible,
    @unchecked Sendable where Value: Decodable
{
    @usableFromInline internal init(_ name: String) { super.init(named: name) }

    public var description: String { return name }
}

public class MusicExtendedAttributeProperty<Root, Value>: PartialMusicAsyncProperty<Root>, CustomStringConvertible,
    @unchecked Sendable where Value: Decodable
{
    @usableFromInline internal init(_ name: String) { super.init(named: name) }

    @usableFromInline internal init(_ name: String, supportedSources: [MusicPropertySource]) {
        super.init(named: name)
    }

    public var description: String { return name }
}

public class MusicRelationshipProperty<Root, RelatedMusicItemType>: PartialMusicAsyncProperty<Root>,
    CustomStringConvertible, @unchecked Sendable
    where RelatedMusicItemType: MusicItem, RelatedMusicItemType: Decodable
{
    @usableFromInline internal init(_ name: String, kind: MusicRelationshipPropertyKind = .model) {
        self.kind = kind
        super.init(named: name)
    }

    @usableFromInline internal init(
        _ name: String, kind: MusicRelationshipPropertyKind = .model, supportedSources: [MusicPropertySource]
    ) {
        self.kind = kind
        super.init(named: name)
    }

    @usableFromInline final internal let kind: MusicRelationshipPropertyKind

    public var description: String { return name }
}

@usableFromInline internal enum MusicRelationshipPropertyKind: Sendable {
    case model
    case association
}

public enum MusicPropertySource: CaseIterable, Codable, Equatable, Hashable, Sendable {
    case catalog
    case library

    public static var allCases: [MusicPropertySource] { return [.catalog, .library] }
}

public protocol MusicPropertyContainer {
    func with(_ properties: [PartialMusicAsyncProperty<Self>]) async throws -> Self
    func with(
        _ properties: [PartialMusicAsyncProperty<Self>], preferredSource: MusicPropertySource
    ) async throws -> Self
    func with(
        _ properties: PartialMusicAsyncProperty<Self>..., preferredSource: MusicPropertySource
    ) async throws -> Self
}

extension MusicPropertyContainer {
    @_alwaysEmitIntoClient public func with(_ properties: PartialMusicAsyncProperty<Self>...) async throws -> Self {
        let list: [PartialMusicAsyncProperty<Self>] = properties
        return try await self.with(list)
    }
}

// More about an item comes from the catalog or the library, neither of which this phone can ask.
extension MusicItem where Self: MusicPropertyContainer, Self: Decodable {
    public func with(_ properties: [PartialMusicAsyncProperty<Self>]) async throws -> Self {
        throw MusicTokenRequestError.permissionDenied
    }

    public func with(
        _ properties: [PartialMusicAsyncProperty<Self>], preferredSource: MusicPropertySource
    ) async throws -> Self {
        throw MusicTokenRequestError.permissionDenied
    }

    public func with(
        _ properties: PartialMusicAsyncProperty<Self>..., preferredSource: MusicPropertySource
    ) async throws -> Self {
        throw MusicTokenRequestError.permissionDenied
    }
}
