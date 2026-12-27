// Exposes log entries and typed message arguments to Swift.
//
// Used by games reading their process log.
// Uses the Objective-C log store, enumerator, and argument properties.
//
// Main parts, in order: entry sequence and argument values.

@_exported import OSLog
import Foundation

extension OSLogStore {
    public func getEntries(
        with options: OSLogEnumerator.Options = [], at position: OSLogPosition? = nil,
        matching predicate: NSPredicate? = nil
    ) throws -> AnySequence<OSLogEntry> {
        let entries = try __entriesEnumerator(options: options, position: position, predicate: predicate)
        return AnySequence {
            AnyIterator { entries.nextObject() as? OSLogEntry }
        }
    }
}

extension OSLogMessageComponent {
    public enum Argument {
        case undefined
        case data(Data)
        case double(Double)
        case signed(Int64)
        case string(String)
        case unsigned(UInt64)
    }

    public var argument: Argument {
        switch argumentCategory {
        case .data: return .data(argumentDataValue ?? Data())
        case .double: return .double(argumentDoubleValue)
        case .int64: return .signed(argumentInt64Value)
        case .string: return .string(argumentStringValue ?? "")
        case .uInt64: return .unsigned(argumentUInt64Value)
        case .undefined: return .undefined
        @unknown default: return .undefined
        }
    }
}
