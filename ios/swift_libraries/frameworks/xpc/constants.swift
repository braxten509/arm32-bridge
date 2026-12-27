// Names XPC's value kinds, fixed values and fixed errors.
//
// Used by Swift code that checks what an XPC value is.
// Uses the objects the system's XPC exports, looked up by name.
//
// Main parts, in order: lookup, value kinds, fixed values, keys, and errors.

import Darwin

private func exportedAddress(_ name: String) -> UnsafeRawPointer {
    // C spells "search every library" as a macro that Swift cannot see.
    guard let address = dlsym(UnsafeMutableRawPointer(bitPattern: -2), name) else {
        fatalError("XPC does not export \(name)")
    }
    return UnsafeRawPointer(address)
}

private func exportedKind(_ name: String) -> xpc_type_t { OpaquePointer(exportedAddress(name)) }

private func exportedObject(_ name: String) -> xpc_object_t {
    unsafeBitCast(exportedAddress(name), to: xpc_object_t.self)
}

private func exportedText(_ name: String) -> UnsafePointer<CChar> {
    exportedAddress(name).load(as: UnsafePointer<CChar>.self)
}

public var XPC_TYPE_CONNECTION: xpc_type_t { exportedKind("_xpc_type_connection") }
public var XPC_TYPE_ENDPOINT: xpc_type_t { exportedKind("_xpc_type_endpoint") }
public var XPC_TYPE_NULL: xpc_type_t { exportedKind("_xpc_type_null") }
public var XPC_TYPE_BOOL: xpc_type_t { exportedKind("_xpc_type_bool") }
public var XPC_TYPE_INT64: xpc_type_t { exportedKind("_xpc_type_int64") }
public var XPC_TYPE_UINT64: xpc_type_t { exportedKind("_xpc_type_uint64") }
public var XPC_TYPE_DOUBLE: xpc_type_t { exportedKind("_xpc_type_double") }
public var XPC_TYPE_DATE: xpc_type_t { exportedKind("_xpc_type_date") }
public var XPC_TYPE_DATA: xpc_type_t { exportedKind("_xpc_type_data") }
public var XPC_TYPE_STRING: xpc_type_t { exportedKind("_xpc_type_string") }
public var XPC_TYPE_UUID: xpc_type_t { exportedKind("_xpc_type_uuid") }
public var XPC_TYPE_FD: xpc_type_t { exportedKind("_xpc_type_fd") }
public var XPC_TYPE_SHMEM: xpc_type_t { exportedKind("_xpc_type_shmem") }
public var XPC_TYPE_ARRAY: xpc_type_t { exportedKind("_xpc_type_array") }
public var XPC_TYPE_DICTIONARY: xpc_type_t { exportedKind("_xpc_type_dictionary") }
public var XPC_TYPE_ERROR: xpc_type_t { exportedKind("_xpc_type_error") }
public var XPC_TYPE_ACTIVITY: xpc_type_t { exportedKind("_xpc_type_activity") }
public var XPC_TYPE_RICH_ERROR: xpc_type_t { exportedKind("_xpc_type_rich_error") }

public var XPC_BOOL_TRUE: xpc_object_t { exportedObject("_xpc_bool_true") }
public var XPC_BOOL_FALSE: xpc_object_t { exportedObject("_xpc_bool_false") }
public var XPC_ARRAY_APPEND: size_t { -1 }

nonisolated(unsafe) public let XPC_ERROR_KEY_DESCRIPTION: UnsafePointer<CChar> =
    exportedText("_xpc_error_key_description")
nonisolated(unsafe) public let XPC_EVENT_KEY_NAME: UnsafePointer<CChar> = exportedText("_xpc_event_key_name")

public var XPC_ERROR_CONNECTION_INTERRUPTED: xpc_object_t { exportedObject("_xpc_error_connection_interrupted") }
public var XPC_ERROR_CONNECTION_INVALID: xpc_object_t { exportedObject("_xpc_error_connection_invalid") }
public var XPC_ERROR_TERMINATION_IMMINENT: xpc_object_t { exportedObject("_xpc_error_termination_imminent") }
public var XPC_ERROR_PEER_CODE_SIGNING_REQUIREMENT: xpc_object_t {
    exportedObject("_xpc_error_peer_code_signing_requirement")
}
