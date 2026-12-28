// Links that stand for an entity, a fixed case or an intent, written with places to fill in.
//
// Used by entities, enums and intents that the app can open by a link.
// Uses the entities, their properties and the parameters.
//
// Main parts, in order: the text to fill in, what may be written into a link, then entities and fixed cases.

import Foundation

/// A link with places that are filled in from the thing it stands for.
struct LinkTemplate<Thing>: @unchecked Sendable {
    enum Part {
        case text(String)
        case place((Thing) async -> String?)
    }

    var parts: [Part] = []

    func url(for thing: Thing) async -> URL? {
        var written = ""
        for part in parts {
            switch part {
            case .text(let text): written += text
            case .place(let value):
                guard let value = await value(thing) else { return nil }
                // A link that is one value alone, such as a whole address, is taken as it is.
                written += parts.count == 1 ? value : linkEscaped(value)
            }
        }
        return URL(string: written)
    }
}

/// Makes a value safe to sit inside a longer link.
func linkEscaped(_ value: String) -> String {
    let plain = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-._~"))
    return value.addingPercentEncoding(withAllowedCharacters: plain) ?? value
}

/// The words a value puts into a link.
func linkText(of value: Any) async -> String? {
    if let value = value as? any CustomURLRepresentationParameterConvertible {
        return await value.urlRepresentationParameter
    }
    if let value = value as? any EntityIdentifierConvertible { return value.entityIdentifierString }
    if let value = value as? any AppEntity { return entityName(value) }
    return "\(value)"
}

private func entityName(_ entity: some AppEntity) -> String { entity.id.entityIdentifierString }

public protocol CustomURLRepresentationParameterConvertible {
    var urlRepresentationParameter: String? { get async }
}

extension String: CustomURLRepresentationParameterConvertible {
    public var urlRepresentationParameter: String? { self }
}

extension Int: CustomURLRepresentationParameterConvertible {
    public var urlRepresentationParameter: String? { String(self) }
}

extension URL: CustomURLRepresentationParameterConvertible {
    public var urlRepresentationParameter: String? { absoluteString }
}

public protocol URLRepresentableEntity: AppEntity, CustomURLRepresentationParameterConvertible {
    static var urlRepresentation: URLRepresentation { get }
}

extension URLRepresentableEntity {
    public typealias URLRepresentation = EntityURLRepresentation<Self>

    public var urlRepresentation: URL? {
        get async { await Self.urlRepresentation.template.url(for: self) }
    }

    public var urlRepresentationParameter: String? { id.entityIdentifierString }
}

public struct EntityURLRepresentation<Entity>: ExpressibleByStringInterpolation where Entity: AppEntity {
    let template: LinkTemplate<Entity>

    public init(_ value: String) { template = LinkTemplate(parts: [.text(value)]) }

    public init(stringLiteral value: String) { self.init(value) }

    public init(stringInterpolation: EntityURLRepresentation<Entity>.StringInterpolation) {
        template = LinkTemplate(parts: stringInterpolation.parts)
    }
}

extension EntityURLRepresentation {
    public struct StringInterpolation: StringInterpolationProtocol {
        public typealias StringLiteralType = String

        var parts: [LinkTemplate<Entity>.Part] = []

        public init(literalCapacity: Int, interpolationCount: Int) {}

        public mutating func appendLiteral(_ literal: String) { parts.append(.text(literal)) }

        public mutating func appendInterpolation<ValueType, Subject>(_ subject: Subject)
        where ValueType: _IntentValue, ValueType: Sendable, Subject: KeyPath<Entity, EntityProperty<ValueType>> {
            let path: KeyPath<Entity, EntityProperty<ValueType>> = subject
            parts.append(.place { await linkText(of: $0[keyPath: path].wrappedValue) })
        }

        public mutating func appendInterpolation(_ subject: EntityURLRepresentation<Entity>.StringInterpolation.Token) {
            parts.append(.place { $0.id.entityIdentifierString })
        }

        public enum Token {
            case id
        }
    }
}

public protocol URLRepresentableEnum: AppEnum, CustomURLRepresentationParameterConvertible {
    static var urlRepresentation: URLRepresentation { get }
}

extension URLRepresentableEnum {
    public typealias URLRepresentation = EnumURLRepresentation<Self>

    public var urlRepresentation: URL? {
        let written = Self.urlRepresentation.written(for: self)
        return written.flatMap { URL(string: $0) }
    }

    public var urlRepresentationParameter: String? { "\(rawValue)" }
}

public struct EnumURLRepresentation<Enum>: ExpressibleByStringInterpolation where Enum: AppEnum {
    private let shared: [StringInterpolation.Part]?
    private let each: [Enum: EnumSingleURLRepresentation]

    public init(_ value: String) {
        shared = [.text(value)]
        each = [:]
    }

    public init(stringLiteral value: String) { self.init(value) }

    public init(stringInterpolation: EnumURLRepresentation<Enum>.StringInterpolation) {
        shared = stringInterpolation.parts
        each = [:]
    }

    public init(_ urlRepresentations: [Enum: EnumURLRepresentation<Enum>.EnumSingleURLRepresentation]) {
        shared = nil
        each = urlRepresentations
    }

    func written(for value: Enum) -> String? {
        guard let parts = shared ?? each[value]?.parts else { return nil }
        return parts.map { part in
            switch part {
            case .text(let text): text
            case .rawValue: linkEscaped("\(value.rawValue)")
            case .named(let other): linkEscaped("\(other.rawValue)")
            }
        }.joined()
    }
}

extension EnumURLRepresentation {
    public struct EnumSingleURLRepresentation: ExpressibleByStringInterpolation {
        public typealias StringInterpolation = EnumURLRepresentation<Enum>.StringInterpolation
        public typealias StringLiteralType = EnumURLRepresentation<Enum>.StringLiteralType

        let parts: [EnumURLRepresentation<Enum>.StringInterpolation.Part]

        public init(stringLiteral value: EnumURLRepresentation<Enum>.StringLiteralType) { parts = [.text(value)] }

        public init(stringInterpolation: EnumURLRepresentation<Enum>.StringInterpolation) {
            parts = stringInterpolation.parts
        }
    }
}

extension EnumURLRepresentation {
    public struct StringInterpolation: StringInterpolationProtocol {
        public typealias StringLiteralType = String

        enum Part {
            case text(String)
            case rawValue
            case named(Enum)
        }

        var parts: [Part] = []

        public init(literalCapacity: Int, interpolationCount: Int) {}

        public mutating func appendLiteral(_ literal: String) { parts.append(.text(literal)) }

        public enum Token {
            case rawValue
        }

        public mutating func appendInterpolation(_ subject: Enum) { parts.append(.named(subject)) }

        public mutating func appendInterpolation(_ subject: EnumURLRepresentation<Enum>.StringInterpolation.Token) {
            parts.append(.rawValue)
        }
    }
}
