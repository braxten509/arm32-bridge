// Swift's values in a record: `record["name"]` with a `String`, an `Int`, an array and the rest.
//
// Used by Swift games that fill and read records and their encrypted values.
// Uses CloudKit's Objective-C record and its key-value protocol.
//
// Main parts, in order: the value protocols, what may be a value, and the subscripts.

@_exported import CloudKit
import CoreLocation
import Foundation

public typealias CKRecordValue = __CKRecordObjCValue

public protocol CKRecordValueProtocol {}

extension NSString: CKRecordValueProtocol {}
extension NSNumber: CKRecordValueProtocol {}
extension NSData: CKRecordValueProtocol {}
extension NSDate: CKRecordValueProtocol {}
extension NSArray: CKRecordValueProtocol {}
extension CLLocation: CKRecordValueProtocol {}
extension CKAsset: CKRecordValueProtocol {}
extension CKRecord.Reference: CKRecordValueProtocol {}

extension String: CKRecordValueProtocol {}
extension Bool: CKRecordValueProtocol {}
extension Int: CKRecordValueProtocol {}
extension Int8: CKRecordValueProtocol {}
extension Int16: CKRecordValueProtocol {}
extension Int32: CKRecordValueProtocol {}
extension Int64: CKRecordValueProtocol {}
extension UInt: CKRecordValueProtocol {}
extension UInt8: CKRecordValueProtocol {}
extension UInt16: CKRecordValueProtocol {}
extension UInt32: CKRecordValueProtocol {}
extension UInt64: CKRecordValueProtocol {}
extension Float: CKRecordValueProtocol {}
extension Double: CKRecordValueProtocol {}
extension Data: CKRecordValueProtocol {}
extension Date: CKRecordValueProtocol {}
extension Array: CKRecordValueProtocol where Element: CKRecordValueProtocol {}

extension CKRecordKeyValueSetting {
    @nonobjc public subscript<Value: CKRecordValueProtocol>(key: CKRecord.FieldKey) -> Value? {
        get { object(forKey: key) as? Value }
        set {
            let object: AnyObject? = newValue.map { $0 as AnyObject }
            setObject(object as? __CKRecordObjCValue, forKey: key)
        }
    }

    @nonobjc public subscript(key: CKRecord.FieldKey) -> (any CKRecordValueProtocol)? {
        get { object(forKey: key) as? any CKRecordValueProtocol }
        set {
            let object: AnyObject? = newValue.map { $0 as AnyObject }
            setObject(object as? __CKRecordObjCValue, forKey: key)
        }
    }
}
