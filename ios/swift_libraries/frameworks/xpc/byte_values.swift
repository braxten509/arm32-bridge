// Lends the bytes of an XPC data value without copying them.
//
// Used by Swift code that passes raw bytes in XPC messages.
// Uses the XPC data value and Swift's borrowed byte span.
//
// Main parts, in order: conversion, array subscripts, and dictionary subscripts.

import Darwin

private func dataObject(_ bytes: RawSpan) -> xpc_object_t {
    bytes.withUnsafeBytes { xpc_data_create($0.baseAddress, $0.count) }
}

extension XPCArray {
    public subscript(index: Int, as type: RawSpan.Type = RawSpan.self) -> RawSpan? {
        @_lifetime(borrow self)
        get {
            guard let value = self[index, as: XPC_TYPE_DATA] else { return nil }
            let buffer = UnsafeRawBufferPointer(
                start: xpc_data_get_bytes_ptr(value), count: xpc_data_get_length(value))
            return _overrideLifetime(RawSpan(_unsafeBytes: buffer), borrowing: self)
        }
    }

    public subscript(index: Int) -> RawSpan? {
        @_lifetime(borrow self)
        get { self[index, as: RawSpan.self] }
        set {
            var value: xpc_object_t?
            if let newValue { value = dataObject(newValue) }
            self[index] = value
        }
    }
}

extension XPCDictionary {
    public subscript(key: String, as type: RawSpan.Type = RawSpan.self) -> RawSpan? {
        @_lifetime(borrow self)
        get {
            guard let value = self[key, as: XPC_TYPE_DATA] else { return nil }
            let buffer = UnsafeRawBufferPointer(
                start: xpc_data_get_bytes_ptr(value), count: xpc_data_get_length(value))
            return _overrideLifetime(RawSpan(_unsafeBytes: buffer), borrowing: self)
        }
    }

    public subscript(key: String) -> RawSpan? {
        @_lifetime(borrow self)
        get { self[key, as: RawSpan.self] }
        set {
            var value: xpc_object_t?
            if let newValue { value = dataObject(newValue) }
            self[key] = value
        }
    }
}
