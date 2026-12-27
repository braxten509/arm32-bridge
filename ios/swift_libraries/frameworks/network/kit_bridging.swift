// Small helpers for the places where the Swift side meets Network's C objects.
//
// Used by the other files added to Swift's Network layer.
// Uses the Objective-C runtime and the dynamic loader.
//
// Main parts, in order: C numbers, private fields, wrapping C objects, data, optional C calls.

import Dispatch
import Foundation
import ObjectiveC
@_exported import Network

/// The number inside a C choice, whatever its width.
func networkNumber<T>(_ value: T) -> Int {
    var copy = value
    return withUnsafeBytes(of: &copy) { bytes in
        switch bytes.count {
        case 1: return Int(bytes.load(as: UInt8.self))
        case 2: return Int(bytes.load(as: UInt16.self))
        case 4: return Int(bytes.load(as: UInt32.self))
        default: return Int(truncatingIfNeeded: bytes.load(as: UInt64.self))
        }
    }
}

/// The C choice with the given number, for numbers that have no named constant.
func networkChoice<T>(_ number: Int, as type: T.Type = T.self) -> T {
    switch MemoryLayout<T>.size {
    case 1: return unsafeBitCast(UInt8(truncatingIfNeeded: number), to: T.self)
    case 2: return unsafeBitCast(UInt16(truncatingIfNeeded: number), to: T.self)
    case 4: return unsafeBitCast(UInt32(truncatingIfNeeded: number), to: T.self)
    default: return unsafeBitCast(UInt64(truncatingIfNeeded: number), to: T.self)
    }
}

/// A stored field that Swift's layer keeps private to its own file.
func privateField<T>(_ name: String, of object: AnyObject, as kind: T.Type = T.self) -> T? {
    guard let field = class_getInstanceVariable(type(of: object), name) else { return nil }
    let place = Unmanaged.passUnretained(object).toOpaque().advanced(by: ivar_getOffset(field))
    return place.assumingMemoryBound(to: T.self).pointee
}

extension NWParameters {
    /// Parameters around a C object that the framework handed over.
    static func wrapping(_ kitObject: nw_parameters_t) -> NWParameters {
        let made = NWParameters()
        // The class only takes a C object in its own file, so the field is written where it lies.
        if let field = class_getInstanceVariable(NWParameters.self, "nw") {
            let place = Unmanaged.passUnretained(made).toOpaque().advanced(by: ivar_getOffset(field))
            place.assumingMemoryBound(to: nw_parameters_t.self).pointee = kitObject
        }
        return made
    }
}

/// The bytes of a C data object.
func networkData(_ content: __DispatchData?) -> Data? {
    content.map { Data($0 as DispatchData) }
}

/// A C data object holding the bytes.
func networkDispatchData(_ data: Data) -> __DispatchData {
    data.withUnsafeBytes { DispatchData(bytes: $0) } as __DispatchData
}

/// A C function that not every version of the system has.
func networkFunction<Function>(_ name: String, as type: Function.Type) -> Function? {
    guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), name) else { return nil }
    return unsafeBitCast(symbol, to: Function.self)
}

/// A value kept beside an object, for settings the C side has no getter for.
func keptValue<T>(_ object: AnyObject, _ key: UnsafeRawPointer, otherwise: T) -> T {
    (objc_getAssociatedObject(object, key) as? KeptBox<T>)?.value ?? otherwise
}

func keepValue<T>(_ object: AnyObject, _ key: UnsafeRawPointer, _ value: T) {
    objc_setAssociatedObject(object, key, KeptBox(value), .OBJC_ASSOCIATION_RETAIN)
}

final class KeptBox<T> {
    let value: T

    init(_ value: T) { self.value = value }
}

/// One key for every setting kept beside an object.
struct KeptKey {
    private let place = UnsafeMutableRawPointer.allocate(byteCount: 1, alignment: 1)

    var pointer: UnsafeRawPointer { UnsafeRawPointer(place) }
}

/// The metadata object of the protocol a C metadata object belongs to.
func specificMetadata(_ metadata: nw_protocol_metadata_t) -> NWProtocolMetadata {
    if nw_protocol_metadata_is_ws(metadata) { return NWProtocolWebSocket.Metadata(metadata) }
    if nw_protocol_metadata_is_quic(metadata) { return NWProtocolQUIC.Metadata(metadata) }
    if nw_protocol_metadata_is_framer_message(metadata) { return NWProtocolFramer.Message(metadata) }
    if nw_protocol_metadata_is_tcp(metadata) { return NWProtocolTCP.Metadata(metadata) }
    if nw_protocol_metadata_is_udp(metadata) { return NWProtocolUDP.Metadata(metadata) }
    if nw_protocol_metadata_is_ip(metadata) { return NWProtocolIP.Metadata(metadata) }
    if nw_protocol_metadata_is_tls(metadata) { return NWProtocolTLS.Metadata(metadata) }
    return NWProtocolMetadata(metadata)
}
