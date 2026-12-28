// A person as a value of an intent: who they are, their name and how to reach them.
//
// Used by intents that message, call or share with someone.
// Uses the value protocol and Transferable. Nothing is looked up in the person's contacts.
//
// Main parts, in order: the person, their identifier, name and handles, and how they are shown and saved.

import CoreTransferable
import Foundation

public struct IntentPerson: Sendable {
    public enum ParameterMode: String {
        case contact
        case email
        case phone
        case emailOrPhone
    }

    public enum Identifier: Equatable, Hashable, Sendable {
        case contact(String)
        case applicationDefined(String)
        case unknown
    }

    public enum Name: Equatable, Sendable {
        case displayName(String)
        case components(PersonNameComponents)
        case unknown
    }

    public struct Handle: Equatable, Hashable, Sendable {
        public enum Value: Sendable, Equatable, Hashable {
            case phoneNumber(String)
            case emailAddress(String)
            case applicationDefined(String)
        }

        public enum Label: Sendable, Equatable, Hashable {
            case home, work, iPhone, mobile, main, homeFax, workFax, pager, other, school
            case custom(String)
        }

        public var value: IntentPerson.Handle.Value
        public var label: IntentPerson.Handle.Label

        public init(_ value: IntentPerson.Handle.Value, label: IntentPerson.Handle.Label = .other) {
            self.value = value
            self.label = label
        }

        public init(phoneNumber phoneNumberString: String, label: IntentPerson.Handle.Label = .other) {
            self.init(.phoneNumber(phoneNumberString), label: label)
        }

        public init(emailAddress emailAddressString: String, label: IntentPerson.Handle.Label = .other) {
            self.init(.emailAddress(emailAddressString), label: label)
        }

        public init(applicationDefined stringValue: String, label labelString: String? = nil) {
            self.init(.applicationDefined(stringValue), label: labelString.map { .custom($0) } ?? .other)
        }
    }

    public var name: IntentPerson.Name
    public var isMe: Bool
    public var identifier: IntentPerson.Identifier
    public var handle: IntentPerson.Handle?
    public var aliases: [IntentPerson.Handle]
    public var image: DisplayRepresentation.Image?

    public init(
        identifier: IntentPerson.Identifier, name: IntentPerson.Name, handle: IntentPerson.Handle?,
        aliases: [IntentPerson.Handle] = [], isMe: Bool = false, image: DisplayRepresentation.Image? = nil
    ) {
        self.identifier = identifier
        self.name = name
        self.handle = handle
        self.aliases = aliases
        self.isMe = isMe
        self.image = image
    }

    public init(handle: IntentPerson.Handle) {
        self.init(identifier: .unknown, name: .unknown, handle: handle)
    }

    /// The text to show for this person: their name, else their address.
    var shownName: String {
        switch name {
        case .displayName(let text): return text
        case .components(let parts): return PersonNameComponentsFormatter().string(from: parts)
        case .unknown:
            switch handle?.value {
            case .phoneNumber(let text), .emailAddress(let text), .applicationDefined(let text): return text
            case nil: return ""
            }
        }
    }
}

extension IntentPerson: DisplayRepresentable {
    public static var typeDisplayRepresentation: TypeDisplayRepresentation { "Person" }

    public var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: LocalizedStringResource(stringLiteral: shownName), image: image)
    }
}

extension IntentPerson: _IntentValue {
    public typealias ValueType = IntentPerson
    public typealias UnwrappedType = IntentPerson

    public static var defaultResolverSpecification: EmptyResolverSpecification<IntentPerson> {
        EmptyResolverSpecification()
    }
}

extension IntentPerson: Transferable {
    public static var transferRepresentation: some TransferRepresentation {
        ProxyRepresentation<IntentPerson, String>(exporting: { (person: IntentPerson) -> String in person.shownName })
    }
}

extension IntentPerson: Codable, Equatable {}
extension IntentPerson.Name: Codable {}
extension IntentPerson.Identifier: Codable {}
extension IntentPerson.Handle: Codable {}
extension IntentPerson.Handle.Value: Codable {}
extension IntentPerson.Handle.Label: Codable {}
