// Intents that are only a link: running one opens the address it writes.
//
// Used by apps whose intents, targets or shortcuts are reached through universal links.
// Uses the link templates in `url_representations.swift`; `intent_runner.swift` does the opening.
//
// Main parts, in order: the protocol, the intents that open one target, and the text to fill in.

import Foundation

public protocol URLRepresentableIntent: AppIntent {
    static var urlRepresentation: URLRepresentation { get }
}

extension URLRepresentableIntent {
    public typealias URLRepresentation = IntentURLRepresentation<Self>

    public var urlRepresentation: URL? {
        get async { await Self.urlRepresentation.template.url(for: self) }
    }

    public func perform() async throws -> Never {
        // Nothing comes back from a link; `intent_runner.swift` opens it instead of calling this.
        throw CancellationError()
    }
}

extension URLRepresentableIntent where Self: OpenIntent, Self.Value: URLRepresentableEntity {
    public static var urlRepresentation: URLRepresentation {
        IntentURLRepresentation(place: { await $0.target.urlRepresentation?.absoluteString })
    }

    public func perform() async throws -> Never {
        throw CancellationError()
    }
}

extension URLRepresentableIntent where Self: OpenIntent, Self.Value: URLRepresentableEnum {
    public static var urlRepresentation: URLRepresentation {
        IntentURLRepresentation(place: { $0.target.urlRepresentation?.absoluteString })
    }

    public func perform() async throws -> Never {
        throw CancellationError()
    }
}

public struct IntentURLRepresentation<Intent>: ExpressibleByStringInterpolation where Intent: AppIntent {
    let template: LinkTemplate<Intent>

    public init(_ value: String) { template = LinkTemplate(parts: [.text(value)]) }

    public init(stringLiteral value: String) { self.init(value) }

    public init(stringInterpolation: IntentURLRepresentation<Intent>.StringInterpolation) {
        template = LinkTemplate(parts: stringInterpolation.parts)
    }

    /// A link that is one value of the intent and nothing else.
    init(place: @escaping (Intent) async -> String?) { template = LinkTemplate(parts: [.place(place)]) }
}

extension IntentURLRepresentation {
    public struct StringInterpolation: StringInterpolationProtocol {
        public typealias StringLiteralType = String

        var parts: [LinkTemplate<Intent>.Part] = []

        public init(literalCapacity: Int, interpolationCount: Int) {}

        public mutating func appendLiteral(_ literal: String) { parts.append(.text(literal)) }

        public mutating func appendInterpolation<ValueType, Subject>(_ subject: Subject)
        where ValueType: _IntentValue, ValueType: Sendable, Subject: KeyPath<Intent, IntentParameter<ValueType>> {
            let path: KeyPath<Intent, IntentParameter<ValueType>> = subject
            parts.append(
                .place { intent in
                    guard let value = intent[keyPath: path].current else { return nil }
                    return await linkText(of: value)
                })
        }
    }
}
