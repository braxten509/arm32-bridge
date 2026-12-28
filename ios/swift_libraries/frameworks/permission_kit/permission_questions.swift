// Asking a parent for permission: this phone has no Family Sharing group, so no question can be sent.
//
// Used by games with chat or friends; the UIKit and SwiftUI libraries beside this one ask the questions.
// Uses Foundation.
//
// Main parts, in order: the errors, the topics, the choices and questions, and the two centres.

import CoreGraphics
import Foundation

public enum AskError: LocalizedError {
    case unknown
    case invalidQuestion
    case contactSyncNotSetup
    case communicationLimitsNotEnabled
    case notAvailable
    case systemError(underlyingError: any Swift.Error)

    public var errorDescription: String? {
        switch self {
        case .unknown: "An unknown error occurred."
        case .invalidQuestion: "The question is not valid."
        case .contactSyncNotSetup: "Contact sync is not set up."
        case .communicationLimitsNotEnabled: "Communication limits are not enabled."
        case .notAvailable: "Asking for permission is not available."
        case .systemError(let underlyingError): underlyingError.localizedDescription
        }
    }
}

public protocol QuestionTopic: Decodable, Encodable {
    static var id: String { get }
}

public struct CommunicationHandle: Hashable, Codable, Sendable {
    public enum Kind: Codable {
        case phoneNumber
        case emailAddress
        case custom
    }

    public var value: String
    public var kind: Kind

    public init(value: String, kind: Kind) {
        self.value = value
        self.kind = kind
    }
}

extension CommunicationHandle.Kind: Equatable {}
extension CommunicationHandle.Kind: Hashable {}

public struct CommunicationTopic: QuestionTopic {
    public static let id: String = "CommunicationTopic"

    public var personInformation: [PersonInformation]
    public var actions: Set<Action>

    public init(personInformation: [PersonInformation], actions: Set<Action>) {
        self.personInformation = personInformation
        self.actions = actions
    }

    public init(personInformation: [PersonInformation]) {
        self.init(personInformation: personInformation, actions: [.communicate])
    }
}

extension CommunicationTopic {
    public enum Action: Codable {
        case friend
        case follow
        case beFollowed
        case call
        case message
        case videoCall
        case audioCall
        case communicate
        case chat
        case connect
    }

    public struct PersonInformation: Codable {
        public var handle: CommunicationHandle
        public var nameComponents: PersonNameComponents?
        public var avatarImage: CGImage?

        private enum CodingKeys: String, CodingKey {
            case handle
            case nameComponents
        }

        public init(
            handle: CommunicationHandle, nameComponents: PersonNameComponents? = nil, avatarImage: CGImage? = nil
        ) {
            self.handle = handle
            self.nameComponents = nameComponents
            self.avatarImage = avatarImage
        }

        public init(from decoder: any Decoder) throws {
            let values = try decoder.container(keyedBy: CodingKeys.self)
            handle = try values.decode(CommunicationHandle.self, forKey: .handle)
            nameComponents = try values.decodeIfPresent(PersonNameComponents.self, forKey: .nameComponents)
            avatarImage = nil
        }

        public func encode(to encoder: any Encoder) throws {
            var values = encoder.container(keyedBy: CodingKeys.self)
            try values.encode(handle, forKey: .handle)
            try values.encodeIfPresent(nameComponents, forKey: .nameComponents)
        }
    }
}

extension CommunicationTopic.Action: Equatable {}
extension CommunicationTopic.Action: Hashable {}

public struct SignificantAppUpdateTopic: QuestionTopic {
    public static let id: String = "SignificantAppUpdateTopic"

    public let description: String

    public init(description: String) { self.description = description }
}

public struct PermissionChoice: Identifiable, Hashable, Codable {
    public enum Answer: Codable {
        case approval
        case denial
    }

    public var id: String { answer == .approval ? "approve" : "decline" }
    public var title: String
    public var answer: Answer

    public static let approve = PermissionChoice(title: "Approve", answer: .approval)
    public static let decline = PermissionChoice(title: "Decline", answer: .denial)

    public static func == (lhs: PermissionChoice, rhs: PermissionChoice) -> Bool {
        lhs.title == rhs.title && lhs.answer == rhs.answer
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(title)
        hasher.combine(answer)
    }
}

extension PermissionChoice.Answer: Equatable {}
extension PermissionChoice.Answer: Hashable {}

final public class PermissionQuestion<Topic>: Identifiable, Codable where Topic: QuestionTopic {
    public let id: UUID
    public let topic: Topic
    public var choices: [PermissionChoice] { [.approve, .decline] }
    public var defaultChoice: PermissionChoice { .decline }
    public var expirationDate: Date?

    private enum CodingKeys: String, CodingKey {
        case id
        case topic
        case expirationDate
    }

    init(topic: Topic) {
        id = UUID()
        self.topic = topic
    }

    public init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        id = try values.decode(UUID.self, forKey: .id)
        topic = try values.decode(Topic.self, forKey: .topic)
        expirationDate = try values.decodeIfPresent(Date.self, forKey: .expirationDate)
    }

    public func encode(to encoder: any Encoder) throws {
        var values = encoder.container(keyedBy: CodingKeys.self)
        try values.encode(id, forKey: .id)
        try values.encode(topic, forKey: .topic)
        try values.encodeIfPresent(expirationDate, forKey: .expirationDate)
    }
}

extension PermissionQuestion where Topic == CommunicationTopic {
    convenience public init(communicationTopic: Topic) { self.init(topic: communicationTopic) }

    convenience public init(handles: [CommunicationHandle]) {
        let people = handles.map { CommunicationTopic.PersonInformation(handle: $0) }
        self.init(topic: CommunicationTopic(personInformation: people))
    }

    convenience public init(handle: CommunicationHandle) { self.init(handles: [handle]) }
}

extension PermissionQuestion where Topic == SignificantAppUpdateTopic {
    convenience public init(significantAppUpdateTopic: Topic) { self.init(topic: significantAppUpdateTopic) }
}

public struct PermissionResponse<Topic> where Topic: QuestionTopic {
    public let question: PermissionQuestion<Topic>
    public let choice: PermissionChoice
}

public enum PermissionFlow: Sendable {
    case acknowledgmentAlert
    case askToApprove
    case approveInPerson
}

extension PermissionFlow: Equatable {}
extension PermissionFlow: Hashable {}

public enum PermissionResult: Sendable {
    case askToApprove(didSend: Bool)
    case approveInPerson(approved: Bool)
    case cancel
}

final public class AskCenter {
    public static let shared = AskCenter()

    private init() {}

    /// A parent's answers; none ever come here, so the sequence waits without end as it would before one.
    public func responses<Topic>(
        for topicType: Topic.Type
    ) -> some AsyncSequence<PermissionResponse<Topic>, Never> where Topic: QuestionTopic {
        AsyncStream<PermissionResponse<Topic>> { _ in }
    }
}

final public class CommunicationLimits {
    public static let current = CommunicationLimits()

    private init() {}

    public var updates: some AsyncSequence<PermissionResponse<CommunicationTopic>, Never> {
        AskCenter.shared.responses(for: CommunicationTopic.self)
    }

    // Nobody is known: the person's contacts are not read and no parent has approved anyone.
    public func isKnownHandle(_ handle: CommunicationHandle) async -> Bool { false }

    public func knownHandles(in handles: Set<CommunicationHandle>) async -> Set<CommunicationHandle> { [] }
}
