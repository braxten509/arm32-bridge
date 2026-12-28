// The container's calls Swift declares itself: long-lived operations, other users and sharing.
//
// Used by Swift games. Nobody else can be found here and nothing can be shared, so these ask Game
// Bridge's operations, which answer as CloudKit does for someone or something it doesn't know.
//
// Main parts, in order: the messages, `configuredWith` and long-lived operations, finding users, share
// participants, share metadata and accepting, asking for access.

import Foundation

@objc protocol ContainerMessages {
    @objc(discoverUserIdentityWithEmailAddress:completionHandler:)
    func identity(email: String, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(discoverUserIdentityWithPhoneNumber:completionHandler:)
    func identity(phone: String, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(discoverUserIdentityWithUserRecordID:completionHandler:)
    func identity(record: CKRecord.ID, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(discoverAllIdentitiesWithCompletionHandler:)
    func allIdentities(done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(fetchShareParticipantWithEmailAddress:completionHandler:)
    func participant(email: String, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(fetchShareParticipantWithPhoneNumber:completionHandler:)
    func participant(phone: String, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(fetchShareParticipantWithUserRecordID:completionHandler:)
    func participant(record: CKRecord.ID, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(fetchShareMetadataWithURL:completionHandler:)
    func metadata(url: NSURL, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(acceptShareMetadata:completionHandler:)
    func accept(metadata: CKShare.Metadata, done: @escaping (AnyObject?, NSError?) -> Void)
    @objc(fetchAllLongLivedOperationIDsWithCompletionHandler:)
    func longLivedIDs(done: @escaping (NSArray?, NSError?) -> Void)
    @objc(fetchLongLivedOperationWithID:completionHandler:)
    func longLived(id: String, done: @escaping (CKOperation?, NSError?) -> Void)
}

extension CKContainer {
    private var messagesOfContainer: ContainerMessages { messages(self, ContainerMessages.self) }

    public enum Application {
        public typealias Permissions = CKContainer.ApplicationPermissions
        public typealias PermissionStatus = CKContainer.ApplicationPermissionStatus
        public typealias PermissionBlock = CKContainer.ApplicationPermissionBlock
    }

    @discardableResult
    public func configuredWith<R>(
        configuration: CKOperation.Configuration? = nil, group: CKOperationGroup? = nil,
        body: (_ configuredContainer: CKContainer) throws -> R
    ) rethrows -> R {
        try body(self)
    }

    @discardableResult
    @preconcurrency public func configuredWith<R>(
        configuration: CKOperation.Configuration? = nil, group: CKOperationGroup? = nil,
        body: @Sendable (_ configuredContainer: CKContainer) async throws -> R
    ) async rethrows -> R {
        try await body(self)
    }

    @inline(never)
    @preconcurrency public func fetchAllLongLivedOperationIDs(
        completionHandler: @escaping @Sendable ([CKOperation.ID]?, Error?) -> Void
    ) {
        messagesOfContainer.longLivedIDs { ids, error in
            completionHandler(ids as? [String], error.map(swiftError))
        }
    }

    public func allLongLivedOperationIDs() async throws -> [CKOperation.ID] {
        try await withCheckedThrowingContinuation { continuation in
            fetchAllLongLivedOperationIDs { ids, error in
                if let error {
                    continuation.resume(throwing: error)
                } else {
                    continuation.resume(returning: ids ?? [])
                }
            }
        }
    }

    @inline(never)
    @preconcurrency public func fetchLongLivedOperation(
        withID operationID: CKOperation.ID,
        completionHandler: @escaping @Sendable (CKOperation?, Error?) -> Void
    ) {
        messagesOfContainer.longLived(id: operationID) { operation, error in
            completionHandler(operation, error.map(swiftError))
        }
    }

    public func longLivedOperation(for operationID: CKOperation.ID) async throws -> CKOperation? {
        let found: Gathered<CKOperation?> = try await withCheckedThrowingContinuation { continuation in
            fetchLongLivedOperation(withID: operationID) { operation, error in
                if let error {
                    continuation.resume(throwing: error)
                } else {
                    continuation.resume(returning: Gathered(operation))
                }
            }
        }
        return found.value
    }

    // MARK: Finding users

    @usableFromInline
    internal func _allUserIdentitiesFromContacts() async throws -> [CKUserIdentity] {
        try await answered { messagesOfContainer.allIdentities(done: $0) } as? [CKUserIdentity] ?? []
    }

    @usableFromInline
    internal func _userIdentity(forEmailAddress email: String) async throws -> CKUserIdentity? {
        try await answered { messagesOfContainer.identity(email: email, done: $0) } as? CKUserIdentity
    }

    @usableFromInline
    internal func _userIdentity(forPhoneNumber phoneNumber: String) async throws -> CKUserIdentity? {
        try await answered { messagesOfContainer.identity(phone: phoneNumber, done: $0) } as? CKUserIdentity
    }

    @usableFromInline
    internal func _userIdentity(forUserRecordID userRecordID: CKRecord.ID) async throws -> CKUserIdentity? {
        try await answered { messagesOfContainer.identity(record: userRecordID, done: $0) } as? CKUserIdentity
    }

    /// Looks several people up at once. Nobody is ever found, so the answer is empty or the error.
    private func discover<Key: Hashable>(
        _ infos: [CKUserIdentity.LookupInfo],
        _ completionHandler: @escaping @Sendable (Result<[Key: CKUserIdentity], Error>) -> Void
    ) {
        let operation = CKDiscoverUserIdentitiesOperation(userIdentityLookupInfos: infos)
        operation.discoverUserIdentitiesResultBlock = { ending in completionHandler(ending.map { _ in [:] }) }
        add(operation)
    }

    @preconcurrency public func discoverUserIdentities(
        forEmailAddresses emails: [String],
        completionHandler: @escaping @Sendable (Result<[String: CKUserIdentity], Error>) -> Void
    ) {
        discover(emails.map { CKUserIdentity.LookupInfo(emailAddress: $0) }, completionHandler)
    }

    public func userIdentities(forEmailAddresses emails: [String]) async throws -> [String: CKUserIdentity] {
        try await waited { discoverUserIdentities(forEmailAddresses: emails, completionHandler: $0) }
    }

    @preconcurrency public func discoverUserIdentities(
        forPhoneNumbers phoneNumbers: [String],
        completionHandler: @escaping @Sendable (Result<[String: CKUserIdentity], Error>) -> Void
    ) {
        discover(phoneNumbers.map { CKUserIdentity.LookupInfo(phoneNumber: $0) }, completionHandler)
    }

    public func userIdentities(forPhoneNumbers phoneNumbers: [String]) async throws -> [String: CKUserIdentity] {
        try await waited { discoverUserIdentities(forPhoneNumbers: phoneNumbers, completionHandler: $0) }
    }

    @preconcurrency public func discoverUserIdentities(
        forUserRecordIDs userRecordIDs: [CKRecord.ID],
        completionHandler: @escaping @Sendable (Result<[CKRecord.ID: CKUserIdentity], Error>) -> Void
    ) {
        discover(userRecordIDs.map { CKUserIdentity.LookupInfo(userRecordID: $0) }, completionHandler)
    }

    public func userIdentities(
        forUserRecordIDs userRecordIDs: [CKRecord.ID]
    ) async throws -> [CKRecord.ID: CKUserIdentity] {
        try await waited { discoverUserIdentities(forUserRecordIDs: userRecordIDs, completionHandler: $0) }
    }

    // MARK: Share participants

    @usableFromInline
    internal func _shareParticipant(forEmailAddress email: String) async throws -> CKShare.Participant {
        try await owed { messagesOfContainer.participant(email: email, done: $0) }
    }

    @usableFromInline
    internal func _shareParticipant(forPhoneNumber phoneNumber: String) async throws -> CKShare.Participant {
        try await owed { messagesOfContainer.participant(phone: phoneNumber, done: $0) }
    }

    @usableFromInline
    internal func _shareParticipant(forUserRecordID userRecordID: CKRecord.ID) async throws -> CKShare.Participant {
        try await owed { messagesOfContainer.participant(record: userRecordID, done: $0) }
    }

    private func participants<Key: Hashable>(
        _ infos: [CKUserIdentity.LookupInfo], _ key: @escaping (CKUserIdentity.LookupInfo) -> Key?,
        _ completionHandler: @escaping @Sendable (
            Result<[Key: Result<CKShare.Participant, Error>], Error>
        ) -> Void
    ) {
        let found = Gathered<[Key: Result<CKShare.Participant, Error>]>([:])
        let operation = CKFetchShareParticipantsOperation(userIdentityLookupInfos: infos)
        operation.perShareParticipantResultBlock = { info, result in
            if let key = key(info) { found.value[key] = result }
        }
        operation.fetchShareParticipantsResultBlock = { ending in
            completionHandler(whole(ending) { found.value })
        }
        add(operation)
    }

    @preconcurrency public func fetchShareParticipants(
        forEmailAddresses emails: [String],
        completionHandler: @escaping @Sendable (
            Result<[String: Result<CKShare.Participant, Error>], Error>
        ) -> Void
    ) {
        participants(
            emails.map { CKUserIdentity.LookupInfo(emailAddress: $0) }, { $0.emailAddress }, completionHandler)
    }

    public func shareParticipants(
        forEmailAddresses emails: [String]
    ) async throws -> [String: Result<CKShare.Participant, Error>] {
        try await waited { fetchShareParticipants(forEmailAddresses: emails, completionHandler: $0) }
    }

    @preconcurrency public func fetchShareParticipants(
        forPhoneNumbers phoneNumbers: [String],
        completionHandler: @escaping @Sendable (
            Result<[String: Result<CKShare.Participant, Error>], Error>
        ) -> Void
    ) {
        participants(
            phoneNumbers.map { CKUserIdentity.LookupInfo(phoneNumber: $0) }, { $0.phoneNumber }, completionHandler)
    }

    public func shareParticipants(
        forPhoneNumbers phoneNumbers: [String]
    ) async throws -> [String: Result<CKShare.Participant, Error>] {
        try await waited { fetchShareParticipants(forPhoneNumbers: phoneNumbers, completionHandler: $0) }
    }

    @preconcurrency public func fetchShareParticipants(
        forUserRecordIDs userRecordIDs: [CKRecord.ID],
        completionHandler: @escaping @Sendable (
            Result<[CKRecord.ID: Result<CKShare.Participant, Error>], Error>
        ) -> Void
    ) {
        participants(
            userRecordIDs.map { CKUserIdentity.LookupInfo(userRecordID: $0) }, { $0.userRecordID },
            completionHandler)
    }

    public func shareParticipants(
        forUserRecordIDs userRecordIDs: [CKRecord.ID]
    ) async throws -> [CKRecord.ID: Result<CKShare.Participant, Error>] {
        try await waited { fetchShareParticipants(forUserRecordIDs: userRecordIDs, completionHandler: $0) }
    }

    public func shareParticipants(
        for lookupInfos: [CKUserIdentity.LookupInfo]
    ) async throws -> [CKUserIdentity.LookupInfo: Result<CKShare.Participant, Error>] {
        try await waited { done in participants(lookupInfos, { $0 }, done) }
    }

    // MARK: Share metadata and accepting

    @usableFromInline
    internal func _shareMetadata(for url: URL) async throws -> CKShare.Metadata {
        try await owed { messagesOfContainer.metadata(url: url as NSURL, done: $0) }
    }

    @preconcurrency public func fetchShareMetadatas(
        for urls: [URL],
        completionHandler: @escaping @Sendable (
            Result<[URL: Result<CKShare.Metadata, Error>], Error>
        ) -> Void
    ) {
        let found = Gathered<[URL: Result<CKShare.Metadata, Error>]>([:])
        let operation = CKFetchShareMetadataOperation(shareURLs: urls)
        operation.perShareMetadataResultBlock = { url, result in found.value[url] = result }
        operation.fetchShareMetadataResultBlock = { ending in completionHandler(whole(ending) { found.value }) }
        add(operation)
    }

    public func shareMetadatas(for urls: [URL]) async throws -> [URL: Result<CKShare.Metadata, Error>] {
        try await waited { fetchShareMetadatas(for: urls, completionHandler: $0) }
    }

    @usableFromInline
    internal func _accept(_ metadata: CKShare.Metadata) async throws -> CKShare {
        try await owed { messagesOfContainer.accept(metadata: metadata, done: $0) }
    }

    @preconcurrency public func accept(
        _ metadatas: [CKShare.Metadata],
        completionHandler: @escaping @Sendable (
            Result<[CKShare.Metadata: Result<CKShare, Error>], Error>
        ) -> Void
    ) {
        let found = Gathered<[CKShare.Metadata: Result<CKShare, Error>]>([:])
        let operation = CKAcceptSharesOperation(shareMetadatas: metadatas)
        operation.perShareResultBlock = { metadata, result in found.value[metadata] = result }
        operation.acceptSharesResultBlock = { ending in completionHandler(whole(ending) { found.value }) }
        add(operation)
    }

    public func accept(
        _ metadatas: [CKShare.Metadata]
    ) async throws -> [CKShare.Metadata: Result<CKShare, Error>] {
        try await waited { accept(metadatas, completionHandler: $0) }
    }

    // MARK: Asking for access

    public func requestShareAccess(for urls: [URL]) async throws -> [URL: Result<Void, Error>] {
        try await waited { completionHandler in
            let found = Gathered<[URL: Result<Void, Error>]>([:])
            let operation = CKShareRequestAccessOperation()
            settings(operation).setShareURLs(urls)
            operation.perShareAccessRequestResultBlock = { url, result in found.value[url] = result }
            operation.shareAccessRequestResultBlock = { ending in completionHandler(whole(ending) { found.value }) }
            add(operation)
        }
    }
}

public typealias CKContainer_Application_Permissions = CKContainer.ApplicationPermissions
public typealias CKContainer_Application_PermissionStatus = CKContainer.ApplicationPermissionStatus
public typealias CKContainer_Application_PermissionBlock = CKContainer.ApplicationPermissionBlock
