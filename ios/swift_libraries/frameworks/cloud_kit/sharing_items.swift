// Offering a share to others: drag and drop, the share sheet and the system sharing screen.
//
// Used by Swift games. Nothing can be shared from this phone, so what is offered fails to load with
// CloudKit's permission error, and the system sharing screen never tells anything.
//
// Main parts, in order: the transfer representation, the item provider's calls, the sharing observer.

import CoreTransferable
import Foundation
import UniformTypeIdentifiers

/// The type a share travels as.
private let shareTypeIdentifier = "com.apple.cloudkit.share"

@available(iOS 16.0, *)
public struct CKShareTransferRepresentation<Item: Transferable>: TransferRepresentation {
    private let exporter: @Sendable (Item) throws -> CKShareTransferRepresentation<Item>.ExportedShare

    public init(
        exporter: @escaping @Sendable (Item) throws -> CKShareTransferRepresentation<Item>.ExportedShare
    ) {
        self.exporter = exporter
    }

    public var body: some TransferRepresentation {
        ProxyRepresentation(exporting: exporter)
    }

    public struct ExportedShare: Transferable, Sendable {
        public static func prepareShare(
            container: CKContainer, allowedSharingOptions: CKAllowedSharingOptions = CKAllowedSharingOptions.standard,
            preparationHandler: @escaping @Sendable () async throws -> CKShare
        ) -> CKShareTransferRepresentation<Item>.ExportedShare {
            ExportedShare()
        }

        public static func existing(
            _ share: CKShare, container: CKContainer,
            allowedSharingOptions: CKAllowedSharingOptions = CKAllowedSharingOptions.standard
        ) -> CKShareTransferRepresentation<Item>.ExportedShare {
            ExportedShare()
        }

        public static var transferRepresentation: some TransferRepresentation {
            DataRepresentation<ExportedShare>(exportedContentType: UTType.url) { _ in
                throw CKError(.permissionFailure)
            }
        }
    }
}

extension NSItemProvider {
    private func registerUnshared() {
        registerDataRepresentation(forTypeIdentifier: shareTypeIdentifier, visibility: .all) { done in
            done(nil, CKError(.permissionFailure))
            return nil
        }
    }

    public func registerCKShare(
        container: CKContainer, allowedSharingOptions: CKAllowedSharingOptions = CKAllowedSharingOptions.standard,
        preparationHandler: @escaping @Sendable () async throws -> CKShare
    ) {
        registerUnshared()
    }

    public func registerCKShare(
        _ share: CKShare, container: CKContainer,
        allowedSharingOptions: CKAllowedSharingOptions = CKAllowedSharingOptions.standard
    ) {
        registerUnshared()
    }
}

extension CKSystemSharingUIObserver {
    @preconcurrency public var systemSharingUIDidSaveShareBlock: (
        @Sendable (_ recordID: CKRecord.ID, _ saveResult: Result<CKShare, Error>) -> Void
    )? {
        get { keptByObject(self, "didSaveShare") }
        set { keepByObject(self, "didSaveShare", newValue) }
    }

    @preconcurrency public var systemSharingUIDidStopSharingBlock: (
        @Sendable (_ recordID: CKRecord.ID, _ deleteResult: Result<Void, Error>) -> Void
    )? {
        get { keptByObject(self, "didStopSharing") }
        set { keepByObject(self, "didStopSharing", newValue) }
    }
}
