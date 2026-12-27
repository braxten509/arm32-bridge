// Reads and writes unique identifiers and open files in XPC collections.
//
// Used by Swift code that passes identifiers or files in XPC messages.
// Uses the XPC identifier and file values, and System's file descriptor.
//
// Main parts, in order: value conversion, array subscripts, and dictionary subscripts.

import Darwin
import System

private func identifier(in value: xpc_object_t?) -> uuid_t? {
    guard let value, let bytes = xpc_uuid_get_bytes(value) else { return nil }
    return UnsafeRawPointer(bytes).loadUnaligned(as: uuid_t.self)
}

private func identifierObject(_ identifier: uuid_t) -> xpc_object_t {
    withUnsafeBytes(of: identifier) { xpc_uuid_create($0.bindMemory(to: UInt8.self).baseAddress!) }
}

private func descriptor(in value: xpc_object_t?) -> FileDescriptor? {
    guard let value else { return nil }
    let copy = xpc_fd_dup(value)
    return copy < 0 ? nil : FileDescriptor(rawValue: copy)
}

extension XPCArray {
    public subscript(index: Int, as type: uuid_t.Type = uuid_t.self) -> uuid_t? {
        identifier(in: self[index, as: XPC_TYPE_UUID])
    }

    public subscript(index: Int) -> uuid_t? {
        get { self[index, as: uuid_t.self] }
        set {
            let value: xpc_object_t? = newValue.map { identifierObject($0) }
            self[index] = value
        }
    }

    public subscript(
        index: Int, as type: uuid_t.Type = uuid_t.self, default defaultValue: @autoclosure () -> uuid_t
    ) -> uuid_t {
        identifier(in: self[index, as: XPC_TYPE_UUID]) ?? defaultValue()
    }

    public subscript(index: Int, as type: FileDescriptor.Type = FileDescriptor.self) -> FileDescriptor? {
        descriptor(in: self[index, as: XPC_TYPE_FD])
    }

    public subscript(index: Int) -> FileDescriptor? {
        get { self[index, as: FileDescriptor.self] }
        set {
            let value: xpc_object_t? = newValue.flatMap { xpc_fd_create($0.rawValue) }
            self[index] = value
        }
    }

    public subscript(
        index: Int, as type: FileDescriptor.Type = FileDescriptor.self,
        default defaultValue: @autoclosure () -> FileDescriptor
    ) -> FileDescriptor {
        descriptor(in: self[index, as: XPC_TYPE_FD]) ?? defaultValue()
    }
}

extension XPCDictionary {
    public subscript(key: String, as type: uuid_t.Type = uuid_t.self) -> uuid_t? {
        identifier(in: self[key, as: XPC_TYPE_UUID])
    }

    public subscript(key: String) -> uuid_t? {
        get { self[key, as: uuid_t.self] }
        set {
            let value: xpc_object_t? = newValue.map { identifierObject($0) }
            self[key] = value
        }
    }

    public subscript(
        key: String, as type: uuid_t.Type = uuid_t.self, default defaultValue: @autoclosure () -> uuid_t
    ) -> uuid_t {
        identifier(in: self[key, as: XPC_TYPE_UUID]) ?? defaultValue()
    }

    public subscript(key: String, as type: FileDescriptor.Type = FileDescriptor.self) -> FileDescriptor? {
        descriptor(in: self[key, as: XPC_TYPE_FD])
    }

    public subscript(key: String) -> FileDescriptor? {
        get { self[key, as: FileDescriptor.self] }
        set {
            let value: xpc_object_t? = newValue.flatMap { xpc_fd_create($0.rawValue) }
            self[key] = value
        }
    }

    public subscript(
        key: String, as type: FileDescriptor.Type = FileDescriptor.self,
        default defaultValue: @autoclosure () -> FileDescriptor
    ) -> FileDescriptor {
        descriptor(in: self[key, as: XPC_TYPE_FD]) ?? defaultValue()
    }
}
