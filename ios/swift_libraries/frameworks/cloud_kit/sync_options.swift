// The sync engine's options, contexts, pending changes and record batches.
//
// Used by Swift games and by `sync_engine.swift`, `sync_state.swift` and `sync_events.swift`.
//
// Main parts, in order: reasons, fetch options, send options, pending changes, record batches, then how
// each describes itself.

import Foundation

extension CKSyncEngine {
    public enum SyncReason: Sendable {
        case scheduled
        case manual
    }

    public struct FetchChangesOptions {
        public enum Scope {
            case all
            case allExcluding([CKRecordZone.ID])
            case zoneIDs([CKRecordZone.ID])

            public func contains(_ zoneID: CKRecordZone.ID) -> Bool {
                switch self {
                case .all: return true
                case .allExcluding(let zones): return !zones.contains(zoneID)
                case .zoneIDs(let zones): return zones.contains(zoneID)
                }
            }
        }

        private var chosenScope: Scope
        private var chosenGroup: CKOperationGroup
        public var scope: Scope {
            get { chosenScope }
            set { chosenScope = newValue }
        }
        public var operationGroup: CKOperationGroup {
            get { chosenGroup }
            set { chosenGroup = newValue }
        }
        public var prioritizedZoneIDs: [CKRecordZone.ID]

        public init(scope: Scope = .all, operationGroup: CKOperationGroup? = nil) {
            chosenScope = scope
            chosenGroup = operationGroup ?? CKOperationGroup()
            prioritizedZoneIDs = []
        }
    }

    public struct FetchChangesContext {
        public let reason: SyncReason
        public let options: FetchChangesOptions
    }

    public struct SendChangesOptions {
        public enum Scope {
            case all
            case allExcluding([CKRecordZone.ID])
            case zoneIDs([CKRecordZone.ID])
            case recordIDs([CKRecord.ID])

            public func contains(_ recordID: CKRecord.ID) -> Bool {
                switch self {
                case .all: return true
                case .allExcluding(let zones): return !zones.contains(recordID.zoneID)
                case .zoneIDs(let zones): return zones.contains(recordID.zoneID)
                case .recordIDs(let records): return records.contains(recordID)
                }
            }

            public func contains(_ pendingChange: PendingRecordZoneChange) -> Bool {
                switch pendingChange {
                case .saveRecord(let id), .deleteRecord(let id): return contains(id)
                }
            }
        }

        private var chosenScope: Scope
        private var chosenGroup: CKOperationGroup
        public var scope: Scope {
            get { chosenScope }
            set { chosenScope = newValue }
        }
        public var operationGroup: CKOperationGroup {
            get { chosenGroup }
            set { chosenGroup = newValue }
        }

        public init(scope: Scope = .all, operationGroup: CKOperationGroup? = nil) {
            chosenScope = scope
            chosenGroup = operationGroup ?? CKOperationGroup()
        }
    }

    public struct SendChangesContext {
        public let reason: SyncReason
        public let options: SendChangesOptions
    }

    public enum PendingRecordZoneChange: Hashable {
        case saveRecord(CKRecord.ID)
        case deleteRecord(CKRecord.ID)
    }

    public enum PendingDatabaseChange: Hashable {
        case saveZone(CKRecordZone)
        case deleteZone(CKRecordZone.ID)
    }

    public struct RecordZoneChangeBatch {
        public var recordsToSave: [CKRecord]
        public var recordIDsToDelete: [CKRecord.ID]
        public var atomicByZone: Bool

        public init(recordsToSave: [CKRecord] = [], recordIDsToDelete: [CKRecord.ID] = [], atomicByZone: Bool = false) {
            self.recordsToSave = recordsToSave
            self.recordIDsToDelete = recordIDsToDelete
            self.atomicByZone = atomicByZone
        }

        public init?(
            pendingChanges: [PendingRecordZoneChange],
            recordProvider: @Sendable (CKRecord.ID) async -> CKRecord?
        ) async {
            var saves: [CKRecord] = []
            var deletions: [CKRecord.ID] = []
            for change in pendingChanges {
                if saves.count + deletions.count >= 400 { break }
                switch change {
                case .deleteRecord(let id): deletions.append(id)
                case .saveRecord(let id):
                    if let record = await recordProvider(id) {
                        saves.append(record)
                    } else {
                        SkippedRecords.shared.add(id)
                    }
                }
            }
            if saves.isEmpty && deletions.isEmpty { return nil }
            self.init(recordsToSave: saves, recordIDsToDelete: deletions)
        }
    }
}

extension CKSyncEngine.FetchChangesOptions.Scope: Equatable {}
extension CKSyncEngine.SendChangesOptions.Scope: Equatable {}

extension CKSyncEngine.SyncReason: CustomStringConvertible {
    public var description: String { self == .manual ? "manual" : "scheduled" }
}

extension CKSyncEngine.FetchChangesOptions: CustomStringConvertible {
    public var description: String { "<FetchChangesOptions scope=\(scope)>" }
}

extension CKSyncEngine.FetchChangesOptions.Scope: CustomStringConvertible {
    public var description: String {
        switch self {
        case .all: return "all"
        case .allExcluding(let zones): return "allExcluding \(zones)"
        case .zoneIDs(let zones): return "zoneIDs \(zones)"
        }
    }
}

extension CKSyncEngine.FetchChangesContext: CustomStringConvertible {
    public var description: String { "<FetchChangesContext reason=\(reason) options=\(options)>" }
}

extension CKSyncEngine.SendChangesOptions: CustomStringConvertible {
    public var description: String { "<SendChangesOptions scope=\(scope)>" }
}

extension CKSyncEngine.SendChangesOptions.Scope: CustomStringConvertible {
    public var description: String {
        switch self {
        case .all: return "all"
        case .allExcluding(let zones): return "allExcluding \(zones)"
        case .zoneIDs(let zones): return "zoneIDs \(zones)"
        case .recordIDs(let records): return "recordIDs \(records)"
        }
    }
}

extension CKSyncEngine.SendChangesContext: CustomStringConvertible {
    public var description: String { "<SendChangesContext reason=\(reason) options=\(options)>" }
}

extension CKSyncEngine.PendingRecordZoneChange: CustomStringConvertible {
    public var description: String {
        switch self {
        case .saveRecord(let id): return "saveRecord \(id)"
        case .deleteRecord(let id): return "deleteRecord \(id)"
        }
    }
}

extension CKSyncEngine.PendingDatabaseChange: CustomStringConvertible {
    public var description: String {
        switch self {
        case .saveZone(let zone): return "saveZone \(zone.zoneID)"
        case .deleteZone(let id): return "deleteZone \(id)"
        }
    }
}

extension CKSyncEngine.RecordZoneChangeBatch: CustomStringConvertible {
    public var description: String {
        "<RecordZoneChangeBatch saves=\(recordsToSave.count) deletes=\(recordIDsToDelete.count)>"
    }
}

/// The records a batch's provider had nothing for, until the engine drops them.
final class SkippedRecords: @unchecked Sendable {
    static let shared = SkippedRecords()
    private let lock = NSLock()
    private var ids: [CKRecord.ID] = []

    func add(_ id: CKRecord.ID) {
        lock.lock()
        ids.append(id)
        lock.unlock()
    }

    func take() -> [CKRecord.ID] {
        lock.lock()
        defer { lock.unlock() }
        let taken = ids
        ids = []
        return taken
    }
}
