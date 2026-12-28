// The list of things shared in a session: files and pictures kept for everyone in it.
//
// Used by programs that let people in a call add attachments.
// Uses CoreTransferable's values, kept in memory: there is nobody to copy them to.
//
// Main parts, in order: the journal, an attachment, then the sequence of the list's changes.

import CoreTransferable
import Foundation

private enum JournalProblem: LocalizedError {
    case otherKind
    case noMetadata

    var errorDescription: String? {
        switch self {
        case .otherKind: return "The attachment holds another kind of value."
        case .noMetadata: return "The attachment was added without metadata."
        }
    }
}

public final class GroupSessionJournal: @unchecked Sendable {
    private let lock = NSLock()
    private var held: [Attachment] = []
    private var watchers: [UUID: AsyncStream<[Attachment]>.Continuation] = [:]
    private var chosen: Attachments?

    public var attachments: GroupSessionJournal.Attachments {
        get {
            lock.lock()
            defer { lock.unlock() }
            return chosen ?? Attachments(journal: self)
        }
        set {
            lock.lock()
            defer { lock.unlock() }
            chosen = newValue
        }
    }

    public convenience init<Activity>(session: GroupSession<Activity>) where Activity: GroupActivity {
        self.init()
    }

    private init() {}

    public func add<ItemType>(_ item: ItemType) async throws -> GroupSessionJournal.Attachment
    where ItemType: Transferable {
        return keep(Attachment(id: UUID(), item: item, metadata: nil))
    }

    public func add<ItemType, MetadataType>(
        _ item: ItemType, metadata: MetadataType
    ) async throws -> GroupSessionJournal.Attachment
    where ItemType: Transferable, MetadataType: Decodable, MetadataType: Encodable {
        let written = try JSONEncoder().encode(metadata)
        return keep(Attachment(id: UUID(), item: item, metadata: written))
    }

    public func remove(attachment: GroupSessionJournal.Attachment) async throws {
        change { list in list.removeAll { $0.id == attachment.id } }
    }

    private func keep(_ attachment: Attachment) -> Attachment {
        change { list in list.append(attachment) }
        return attachment
    }

    private func change(_ body: (inout [Attachment]) -> Void) {
        lock.lock()
        defer { lock.unlock() }
        body(&held)
        for watcher in watchers.values { watcher.yield(held) }
    }

    fileprivate func updates() -> AsyncStream<[Attachment]> {
        return AsyncStream { continuation in
            let key = UUID()
            lock.lock()
            watchers[key] = continuation
            if !held.isEmpty { continuation.yield(held) }
            lock.unlock()
            continuation.onTermination = { [weak self] _ in self?.forget(key) }
        }
    }

    private func forget(_ key: UUID) {
        lock.lock()
        defer { lock.unlock() }
        watchers[key] = nil
    }
}

extension GroupSessionJournal {
    public struct Attachment: Identifiable, Sendable {
        public var id: UUID
        let item: any Transferable
        let metadata: Data?

        public func load<AttachmentType>(_ attachmentType: AttachmentType.Type) async throws -> AttachmentType
        where AttachmentType: Transferable {
            guard let found = item as? AttachmentType else { throw JournalProblem.otherKind }
            return found
        }

        public func loadMetadata<MetadataType>(of: MetadataType.Type) async throws -> MetadataType
        where MetadataType: Decodable, MetadataType: Encodable {
            guard let metadata = metadata else { throw JournalProblem.noMetadata }
            return try JSONDecoder().decode(MetadataType.self, from: metadata)
        }
    }
}

extension GroupSessionJournal {
    public struct Attachments: AsyncSequence, @unchecked Sendable {
        public typealias Element = [GroupSessionJournal.Attachment]

        let journal: GroupSessionJournal

        public func makeAsyncIterator() -> GroupSessionJournal.Attachments.Iterator {
            return Iterator(journal.updates())
        }

        public struct Iterator: AsyncIteratorProtocol, @unchecked Sendable {
            private var changes: AsyncStream<[GroupSessionJournal.Attachment]>.Iterator

            init(_ stream: AsyncStream<[GroupSessionJournal.Attachment]>) {
                changes = stream.makeAsyncIterator()
            }

            public mutating func next() async -> [GroupSessionJournal.Attachment]? {
                return await changes.next()
            }
        }
    }
}
