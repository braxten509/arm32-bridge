// Converts the call provider's handle types to Swift values.
//
// Used by apps configuring how callers are identified.
// Uses the Objective-C provider configuration's set of numbers.
//
// Main parts, in order: reading and writing supported handle types.

@_exported import CallKit
import Foundation

extension CXProviderConfiguration {
    @nonobjc public final var supportedHandleTypes: Set<CXHandle.HandleType> {
        get {
            let numbers = __supportedHandleTypes as Set<NSNumber>?
            return Set((numbers ?? []).compactMap { CXHandle.HandleType(rawValue: $0.intValue) })
        }
        set {
            __supportedHandleTypes = Set(newValue.map { NSNumber(value: $0.rawValue) })
        }
    }
}
