// The names Apple's assistant gives to common kinds of intent, entity and list, as apps declare them.
//
// Used by types marked `@AppIntent(schema:)` and the like. This phone has no assistant to read the names.
// Uses the intents and entities. The long lists of names (`.books.openBook` and the rest) are copied into each
// app when it is built, so only the types that carry a name are needed here.
//
// Main parts, in order: the protocols of assistant types, then the two families of schema values.

import Foundation

public protocol AssistantIntent: AppIntent {}
public protocol AssistantEntity: AppEntity {}
public protocol AssistantEnum: AppEnum {}

public protocol AssistantSchemaIntent: AssistantIntent {
    static var isAssistantOnly: Bool { get }
}

extension AssistantSchemaIntent {
    public static var isAssistantOnly: Bool { false }

    public static var title: LocalizedStringResource { LocalizedStringResource(stringLiteral: "\(Self.self)") }
}

public protocol AssistantSchemaEntity: AssistantEntity {
    static var isAssistantOnly: Bool { get }
}

extension AssistantSchemaEntity {
    public static var isAssistantOnly: Bool { false }

    public static var typeDisplayRepresentation: TypeDisplayRepresentation {
        TypeDisplayRepresentation(name: LocalizedStringResource(stringLiteral: "\(Self.self)"))
    }
}

public protocol AssistantSchemaEnum: AssistantEnum {
    static var isAssistantOnly: Bool { get }
}

extension AssistantSchemaEnum {
    public static var isAssistantOnly: Bool { false }

    public static var typeDisplayRepresentation: TypeDisplayRepresentation {
        TypeDisplayRepresentation(name: LocalizedStringResource(stringLiteral: "\(Self.self)"))
    }

    public static var caseDisplayRepresentations: [Self: DisplayRepresentation] {
        let named = allCases.map { ($0, DisplayRepresentation(stringLiteral: "\($0.rawValue)")) }
        return Dictionary(named, uniquingKeysWith: { first, _ in first })
    }
}

public struct AppSchema: Sendable {
    @_marker public protocol Kind {}

    public let identifier: String

    public struct Intent: AppSchemaIntent, AppSchema.Kind, Sendable {
        let identifier: String

        @usableFromInline init(_ identifier: String) { self.identifier = identifier }
    }

    public struct Entity: AppSchemaEntity, AppSchema.Kind, Sendable {
        let identifier: String

        @usableFromInline init(_ identifier: String) { self.identifier = identifier }
    }

    public struct Enum: AppSchemaEnum, AppSchema.Kind, Sendable {
        let identifier: String

        @usableFromInline init(_ identifier: String) { self.identifier = identifier }
    }

    public init(_ schema: some AppSchemaIntent) { identifier = (schema as Any as? Intent)?.identifier ?? "" }

    public init(_ schema: some AppSchemaEntity) { identifier = (schema as Any as? Entity)?.identifier ?? "" }

    public init(_ schema: some AppSchemaEnum) { identifier = (schema as Any as? Enum)?.identifier ?? "" }
}

@_marker public protocol AppSchemaIntent: AppSchema.Kind {}
@_marker public protocol AppSchemaEntity: AppSchema.Kind {}
@_marker public protocol AppSchemaEnum: AppSchema.Kind {}

public enum AssistantSchemas {
    @_marker public protocol Model {}
    @_marker public protocol Intent: AssistantSchemas.Model {}
    @_marker public protocol Entity: AssistantSchemas.Model {}
    @_marker public protocol Enum: AssistantSchemas.Model {}

    public struct IntentSchema: AssistantSchemas.Intent {}
    public struct EntitySchema: AssistantSchemas.Entity {}
    public struct EnumSchema: AssistantSchemas.Enum {}
}

extension AssistantSchemas {
    @_marker public protocol BrowserIntent: AssistantSchemas.Model {}
}

/// The names of a browser's intents hang on this; the app's own copy of each name makes its value.
private struct BrowserNames: AssistantSchemas.BrowserIntent {}

extension AssistantSchemas.Intent where Self == AssistantSchemas.IntentSchema {
    public static var browser: some AssistantSchemas.BrowserIntent { BrowserNames() }
}

public struct AssistantSchema: Sendable {
    public let identifier: String

    public struct IntentSchema: AssistantSchemas.Intent, Sendable {
        let identifier: String

        @usableFromInline init(_ identifier: String) { self.identifier = identifier }
    }

    public struct EntitySchema: AssistantSchemas.Entity, Sendable {
        let identifier: String

        @usableFromInline init(_ identifier: String) { self.identifier = identifier }
    }

    public struct EnumSchema: AssistantSchemas.Enum, Sendable {
        let identifier: String

        @usableFromInline init(_ identifier: String) { self.identifier = identifier }
    }

    public init(_ schema: some AssistantSchemas.Intent) {
        identifier = (schema as Any as? IntentSchema)?.identifier ?? ""
    }

    public init(_ schema: some AssistantSchemas.Entity) {
        identifier = (schema as Any as? EntitySchema)?.identifier ?? ""
    }

    public init(_ schema: some AssistantSchemas.Enum) {
        identifier = (schema as Any as? EnumSchema)?.identifier ?? ""
    }
}
