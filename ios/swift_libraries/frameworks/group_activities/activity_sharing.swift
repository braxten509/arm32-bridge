// An activity as something to drag or share: its saved form, under a type of its own.
//
// Used by programs whose shared items can also start SharePlay.
// Uses CoreTransferable and the item provider.
//
// Main parts, in order: the transfer form, the default for activities, then the item provider.

import CoreTransferable
import Foundation
import UniformTypeIdentifiers

private let activityType = UTType(exportedAs: "com.apple.group-activities.activity")

public struct GroupActivityTransferRepresentation<Item>: TransferRepresentation where Item: Transferable {
    private let written: @Sendable (Item) async throws -> Data

    public init<ActivityType>(
        exporting: @escaping @Sendable (Item) async throws -> ActivityType
    ) where ActivityType: GroupActivity {
        written = { item in try JSONEncoder().encode(try await exporting(item)) }
    }

    public var body: some TransferRepresentation<Item> {
        return DataRepresentation<Item>(exportedContentType: activityType, exporting: written)
    }
}

extension GroupActivity where Self: Transferable {
    public static var transferRepresentation: some TransferRepresentation<Self> {
        return DataRepresentation<Self>(exportedContentType: activityType) { activity in
            try JSONEncoder().encode(activity)
        }
    }
}

private func offer(_ provider: NSItemProvider, _ written: @escaping @Sendable () async throws -> Data) {
    provider.registerDataRepresentation(for: activityType, visibility: .all) { done in
        Task {
            do { done(try await written(), nil) } catch { done(nil, error) }
        }
        return nil
    }
}

extension NSItemProvider {
    @nonobjc public func registerGroupActivity<ActivityType>(
        preparationHandler: @escaping () async throws -> ActivityType
    ) where ActivityType: GroupActivity {
        offer(self) { try JSONEncoder().encode(try await preparationHandler()) }
    }

    @nonobjc public func registerGroupActivity<ActivityType>(_ activity: ActivityType)
    where ActivityType: GroupActivity {
        offer(self) { try JSONEncoder().encode(activity) }
    }
}
