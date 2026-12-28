// Which database a persistent container's options name, in CloudKit's own type.
//
// Used by Swift games. Uses the Objective-C options' number for the database's scope.
//
// Main parts, in order: `databaseScope`.

@_exported import CloudKit
@_exported import CoreData

extension NSPersistentCloudKitContainerOptions {
    public var databaseScope: CKDatabase.Scope {
        get { CKDatabase.Scope(rawValue: __databaseScope) ?? .private }
        set { __databaseScope = newValue.rawValue }
    }
}
