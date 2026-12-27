// Names the C calls for entry headers, field key sets and extended attributes.
//
// Used by the header, key set and attribute classes.
// Uses the system's Apple Archive functions, called by their plain names.
//
// Main parts, in order: headers, header fields, key sets, and extended attributes.

@_silgen_name("AAHeaderCreate")
func aaNewHeader() -> OpaquePointer?
@_silgen_name("AAHeaderCreateWithEncodedData")
func aaDecodedHeader(_ count: Int, _ data: UnsafePointer<UInt8>?) -> OpaquePointer?
@_silgen_name("AAHeaderClone")
func aaCloneHeader(_ header: OpaquePointer) -> OpaquePointer?
@_silgen_name("AAHeaderDestroy")
func aaDestroyHeader(_ header: OpaquePointer)
@_silgen_name("AAHeaderClear")
@discardableResult func aaClearHeader(_ header: OpaquePointer) -> Int32
@_silgen_name("AAHeaderGetEncodedSize")
func aaEncodedSize(_ header: OpaquePointer) -> Int
@_silgen_name("AAHeaderGetEncodedData")
func aaEncodedData(_ header: OpaquePointer) -> UnsafePointer<UInt8>?

@_silgen_name("AAHeaderGetFieldCount")
func aaFieldCount(_ header: OpaquePointer) -> UInt32
@_silgen_name("AAHeaderGetFieldType")
func aaFieldType(_ header: OpaquePointer, _ index: UInt32) -> Int32
@_silgen_name("AAHeaderGetFieldKey")
func aaFieldKey(_ header: OpaquePointer, _ index: UInt32) -> UInt32
@_silgen_name("AAHeaderGetKeyIndex")
func aaKeyIndex(_ header: OpaquePointer, _ key: UInt32) -> Int32
@_silgen_name("AAHeaderRemoveField")
@discardableResult func aaRemoveField(_ header: OpaquePointer, _ index: UInt32) -> Int32
@_silgen_name("AAHeaderGetFieldUInt")
func aaNumber(_ header: OpaquePointer, _ index: UInt32, _ value: UnsafeMutablePointer<UInt64>) -> Int32
@_silgen_name("AAHeaderGetFieldString")
func aaString(
    _ header: OpaquePointer, _ index: UInt32, _ capacity: Int, _ value: UnsafeMutablePointer<CChar>?,
    _ length: UnsafeMutablePointer<Int>
) -> Int32
@_silgen_name("AAHeaderGetFieldHash")
func aaHash(
    _ header: OpaquePointer, _ index: UInt32, _ capacity: Int, _ function: UnsafeMutablePointer<UInt32>,
    _ value: UnsafeMutablePointer<UInt8>
) -> Int32
@_silgen_name("AAHeaderGetFieldTimespec")
func aaTimespec(_ header: OpaquePointer, _ index: UInt32, _ value: UnsafeMutableRawPointer) -> Int32
@_silgen_name("AAHeaderGetFieldBlob")
func aaBlob(
    _ header: OpaquePointer, _ index: UInt32, _ size: UnsafeMutablePointer<UInt64>,
    _ offset: UnsafeMutablePointer<UInt64>
) -> Int32
@_silgen_name("AAHeaderSetFieldFlag")
@discardableResult func aaSetFlag(_ header: OpaquePointer, _ index: UInt32, _ key: UInt32) -> Int32
@_silgen_name("AAHeaderSetFieldUInt")
@discardableResult func aaSetNumber(_ header: OpaquePointer, _ index: UInt32, _ key: UInt32, _ value: UInt64) -> Int32
@_silgen_name("AAHeaderSetFieldString")
@discardableResult func aaSetString(
    _ header: OpaquePointer, _ index: UInt32, _ key: UInt32, _ value: UnsafePointer<CChar>, _ length: Int
) -> Int32
@_silgen_name("AAHeaderSetFieldHash")
@discardableResult func aaSetHash(
    _ header: OpaquePointer, _ index: UInt32, _ key: UInt32, _ function: UInt32, _ value: UnsafePointer<UInt8>
) -> Int32
// The C call takes the whole time by value, which travels like these two numbers.
@_silgen_name("AAHeaderSetFieldTimespec")
@discardableResult func aaSetTimespec(
    _ header: OpaquePointer, _ index: UInt32, _ key: UInt32, _ seconds: Int, _ nanoseconds: Int
) -> Int32
@_silgen_name("AAHeaderSetFieldBlob")
@discardableResult func aaSetBlob(_ header: OpaquePointer, _ index: UInt32, _ key: UInt32, _ size: UInt64) -> Int32

@_silgen_name("AAFieldKeySetCreate")
func aaNewKeySet() -> OpaquePointer?
@_silgen_name("AAFieldKeySetCreateWithString")
func aaKeySet(_ text: UnsafePointer<CChar>) -> OpaquePointer?
@_silgen_name("AAFieldKeySetClone")
func aaCloneKeySet(_ keys: OpaquePointer) -> OpaquePointer?
@_silgen_name("AAFieldKeySetDestroy")
func aaDestroyKeySet(_ keys: OpaquePointer)
@_silgen_name("AAFieldKeySetGetKeyCount")
func aaKeyCount(_ keys: OpaquePointer) -> UInt32
@_silgen_name("AAFieldKeySetGetKey")
func aaKey(_ keys: OpaquePointer, _ index: UInt32) -> UInt32
@_silgen_name("AAFieldKeySetClear")
@discardableResult func aaClearKeys(_ keys: OpaquePointer) -> Int32
@_silgen_name("AAFieldKeySetInsertKey")
@discardableResult func aaInsertKey(_ keys: OpaquePointer, _ key: UInt32) -> Int32
@_silgen_name("AAFieldKeySetRemoveKey")
@discardableResult func aaRemoveKey(_ keys: OpaquePointer, _ key: UInt32) -> Int32

@_silgen_name("AAEntryXATBlobCreate")
func aaNewAttributes() -> OpaquePointer?
@_silgen_name("AAEntryXATBlobCreateWithEncodedData")
func aaDecodedAttributes(_ count: Int, _ data: UnsafePointer<UInt8>?) -> OpaquePointer?
@_silgen_name("AAEntryXATBlobCreateWithPath")
func aaPathAttributes(
    _ directory: UnsafePointer<CChar>, _ path: UnsafePointer<CChar>, _ flags: UInt64
) -> OpaquePointer?
@_silgen_name("AAEntryXATBlobDestroy")
func aaDestroyAttributes(_ blob: OpaquePointer)
@_silgen_name("AAEntryXATBlobClear")
@discardableResult func aaClearAttributes(_ blob: OpaquePointer) -> Int32
@_silgen_name("AAEntryXATBlobApplyToPath")
func aaApplyAttributes(
    _ blob: OpaquePointer, _ directory: UnsafePointer<CChar>, _ path: UnsafePointer<CChar>, _ flags: UInt64
) -> Int32
@_silgen_name("AAEntryXATBlobGetEntryCount")
func aaAttributeCount(_ blob: OpaquePointer) -> UInt32
@_silgen_name("AAEntryXATBlobGetEntry")
func aaAttribute(
    _ blob: OpaquePointer, _ index: UInt32, _ keyCapacity: Int, _ key: UnsafeMutablePointer<CChar>?,
    _ keyLength: UnsafeMutablePointer<Int>, _ dataCapacity: Int, _ data: UnsafeMutablePointer<UInt8>?,
    _ dataSize: UnsafeMutablePointer<Int>
) -> Int32
@_silgen_name("AAEntryXATBlobAppendEntry")
@discardableResult func aaAppendAttribute(
    _ blob: OpaquePointer, _ key: UnsafePointer<CChar>, _ data: UnsafePointer<UInt8>?, _ count: Int
) -> Int32
@_silgen_name("AAEntryXATBlobGetEncodedSize")
func aaAttributesSize(_ blob: OpaquePointer) -> Int
@_silgen_name("AAEntryXATBlobGetEncodedData")
func aaAttributesData(_ blob: OpaquePointer) -> UnsafePointer<UInt8>?
