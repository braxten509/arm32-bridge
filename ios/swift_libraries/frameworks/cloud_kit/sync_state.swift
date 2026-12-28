// The sync engine's state: what is pending, and what a game saves of it.
//
// Used by Swift games and by `sync_engine.swift`. Uses Game Bridge's Objective-C state through
// `sync_messages.swift`.
//
// Main parts, in order: the saved form, the pending changes, and adding and removing them.

import Foundation

extension CKSyncEngine {
    public final class State: @unchecked Sendable {
        /// What a game saves and gives back at the next start.
        public struct Serialization: Codable {
            let data: Data

            init(data: Data) {
                self.data = data
            }
        }

        private let object: SyncStateMessages

        init(_ object: AnyObject) {
            self.object = messages(object, SyncStateMessages.self)
        }

        public var pendingRecordZoneChanges: [PendingRecordZoneChange] {
            object.pendingRecordZoneChanges.compactMap { item in
                let change = messages(item as AnyObject, SyncChangeMessages.self)
                guard let id = change.recordID else { return nil }
                return change.type == 0 ? .saveRecord(id) : .deleteRecord(id)
            }
        }

        public var pendingDatabaseChanges: [PendingDatabaseChange] {
            object.pendingDatabaseChanges.compactMap { item in
                let change = messages(item as AnyObject, SyncChangeMessages.self)
                if change.type != 0 {
                    return change.zoneID.map { .deleteZone($0) }
                }
                return change.zone.map { .saveZone($0) }
            }
        }

        public var hasPendingUntrackedChanges: Bool {
            get { object.hasPendingUntrackedChanges }
            set { object.setHasPendingUntrackedChanges(newValue) }
        }

        public var zoneIDsWithUnfetchedServerChanges: [CKRecordZone.ID] {
            object.zoneIDsWithUnfetchedServerChanges.compactMap { $0 as? CKRecordZone.ID }
        }

        public func add(pendingRecordZoneChanges: [PendingRecordZoneChange]) {
            object.addPendingRecordZoneChanges(pendingRecordZoneChanges.map(Self.object(for:)))
        }

        public func remove(pendingRecordZoneChanges: [PendingRecordZoneChange]) {
            object.removePendingRecordZoneChanges(pendingRecordZoneChanges.map(Self.object(for:)))
        }

        public func add(pendingDatabaseChanges: [PendingDatabaseChange]) {
            object.addPendingDatabaseChanges(pendingDatabaseChanges.map(Self.object(for:)))
        }

        public func remove(pendingDatabaseChanges: [PendingDatabaseChange]) {
            object.removePendingDatabaseChanges(pendingDatabaseChanges.map(Self.object(for:)))
        }

        private static func object(for change: PendingRecordZoneChange) -> AnyObject {
            let made = madeObject("CKSyncEnginePendingRecordZoneChange")
            let fields = messages(made, SyncChangeMessages.self)
            switch change {
            case .saveRecord(let id):
                fields.setRecordID(id)
                fields.setType(0)
            case .deleteRecord(let id):
                fields.setRecordID(id)
                fields.setType(1)
            }
            return made
        }

        private static func object(for change: PendingDatabaseChange) -> AnyObject {
            let made = madeObject("CKSyncEnginePendingDatabaseChange")
            let fields = messages(made, SyncChangeMessages.self)
            switch change {
            case .saveZone(let zone):
                fields.setZoneID(zone.zoneID)
                fields.setType(0)
            case .deleteZone(let id):
                fields.setZoneID(id)
                fields.setType(1)
            }
            return made
        }
    }
}
