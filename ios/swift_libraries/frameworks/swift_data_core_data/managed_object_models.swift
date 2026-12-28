// Core Data's object model for SwiftData's types, so an app can use both on the same store.
//
// Used by apps that import SwiftData and Core Data. Apple keeps this in `_SwiftData_CoreData`,
// and so do we. Uses the model builder inside SwiftData.
//
// Main parts, in order: from a schema, from model types, and the older call on a model.

import CoreData
import Foundation
import SwiftData

@_exported import SwiftData

extension NSManagedObjectModel {
    public static func makeManagedObjectModel(
        for schema: Schema, mergedWith managedObjectModel: NSManagedObjectModel? = nil
    ) -> NSManagedObjectModel? {
        schema._coreDataManagedObjectModel(mergedWith: managedObjectModel as Any) as? NSManagedObjectModel
    }

    public static func makeManagedObjectModel(
        for entityTypes: [any PersistentModel.Type], mergedWith managedObjectModel: NSManagedObjectModel? = nil
    ) -> NSManagedObjectModel? {
        makeManagedObjectModel(for: Schema(entityTypes), mergedWith: managedObjectModel)
    }

    public static func makeManagedObjectModel(
        for entityTypes: any PersistentModel.Type..., mergedWith managedObjectModel: NSManagedObjectModel? = nil
    ) -> NSManagedObjectModel? {
        makeManagedObjectModel(for: Schema(entityTypes), mergedWith: managedObjectModel)
    }

    public func makeManagedObjectModel(
        for schema: Schema, mergedWith managedObjectModel: NSManagedObjectModel? = nil
    ) -> NSManagedObjectModel? {
        NSManagedObjectModel.makeManagedObjectModel(for: schema, mergedWith: managedObjectModel)
    }
}
