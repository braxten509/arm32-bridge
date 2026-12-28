// The errors SwiftData throws.
//
// Used throughout this library and by apps that catch them.
// Uses nothing else.
//
// Main parts, in order: the error's cases, comparing and matching, and the data stores' errors.

import Foundation

public struct SwiftDataError: Error, Hashable {
    /// Named as Apple's is, which shows in an error's description.
    enum _Error: Hashable {
        case includePendingChangesWithBatchSize, unsupportedPredicate, unsupportedKeyPath
        case sortingPendingChangesWithIdentifiers, unsupportedSortDescriptor, duplicateConfiguration
        case configurationFileNameTooLong, configurationFileNameContainsInvalidCharacters
        case configurationSchemaNotFoundInContainerSchema, loadIssueModelContainer, modelValidationFailure
        case missingModelContext, backwardMigration, unknownSchema, unknownDataStoreSchema
        case historyTokenExpired, invalidTransactionFetchRequest
    }

    let _error: _Error
    let _explanation: String?

    private init(_ error: _Error) {
        _error = error
        _explanation = nil
    }

    /// The same error with words on what it was about.
    init(_ error: SwiftDataError, explanation: String) {
        _error = error._error
        _explanation = explanation
    }

    public static func == (lhs: SwiftDataError, rhs: SwiftDataError) -> Bool {
        lhs._error == rhs._error
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(_error)
    }

    public static let includePendingChangesWithBatchSize = SwiftDataError(.includePendingChangesWithBatchSize)
    public static let unsupportedPredicate = SwiftDataError(.unsupportedPredicate)
    public static let unsupportedKeyPath = SwiftDataError(.unsupportedKeyPath)
    public static let sortingPendingChangesWithIdentifiers = SwiftDataError(.sortingPendingChangesWithIdentifiers)
    public static let unsupportedSortDescriptor = SwiftDataError(.unsupportedSortDescriptor)
    public static let duplicateConfiguration = SwiftDataError(.duplicateConfiguration)
    public static let configurationFileNameTooLong = SwiftDataError(.configurationFileNameTooLong)
    public static let configurationFileNameContainsInvalidCharacters =
        SwiftDataError(.configurationFileNameContainsInvalidCharacters)
    public static let configurationSchemaNotFoundInContainerSchema =
        SwiftDataError(.configurationSchemaNotFoundInContainerSchema)
    public static let loadIssueModelContainer = SwiftDataError(.loadIssueModelContainer)
    public static let modelValidationFailure = SwiftDataError(.modelValidationFailure)
    public static let missingModelContext = SwiftDataError(.missingModelContext)
    public static let backwardMigration = SwiftDataError(.backwardMigration)
    public static let unknownSchema = SwiftDataError(.unknownSchema)
    public static let unknownDataStoreSchema = SwiftDataError(.unknownDataStoreSchema)
    public static let historyTokenExpired = SwiftDataError(.historyTokenExpired)
    public static let invalidTransactionFetchRequest = SwiftDataError(.invalidTransactionFetchRequest)

    public var hashValue: Int {
        var hasher = Hasher()
        hash(into: &hasher)
        return hasher.finalize()
    }
}

extension SwiftDataError {
    public static func ~= (lhs: SwiftDataError, rhs: any Error) -> Bool {
        (rhs as? SwiftDataError) == lhs
    }
}

public enum DataStoreError: Error {
    case unsupportedFeature
    case preferInMemoryFilter
    case preferInMemorySort
    case invalidPredicate
}
