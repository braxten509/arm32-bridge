// Reads and writes typed values in an XPC array.
//
// Used by Swift code working with XPC messages.
// Uses the XPC value constructors and accessors.
//
// Main parts, in order: typed subscripts and their defaults.

import Darwin

extension XPCArray {
    public subscript(index: Int, as type: Bool.Type = Bool.self) -> Bool? {
        guard let value = self[index, as: XPC_TYPE_BOOL] else { return nil }
        return xpc_bool_get_value(value)
    }

    public subscript(index: Int) -> Bool? {
        get { self[index, as: Bool.self] }
        set {
            let value: xpc_object_t? = newValue.map { xpc_bool_create($0) }
            self[index] = value
        }
    }

    public subscript(
        index: Int, as type: Bool.Type = Bool.self, default defaultValue: @autoclosure () -> Bool
    ) -> Bool {
        self[index, as: type] ?? defaultValue()
    }

    public subscript(index: Int, as type: String.Type = String.self) -> String? {
        guard let value = self[index, as: XPC_TYPE_STRING] else { return nil }
        let bytes: UnsafePointer<CChar>? = xpc_string_get_string_ptr(value)
        return bytes.map { String(cString: $0) }
    }

    public subscript(index: Int) -> String? {
        get { self[index, as: String.self] }
        set {
            let value: xpc_object_t? = newValue.map { $0.withCString { xpc_string_create($0) } }
            self[index] = value
        }
    }

    public subscript<Number: BinaryFloatingPoint>(index: Int, as type: Number.Type = Number.self) -> Number? {
        guard let value = self[index, as: XPC_TYPE_DOUBLE] else { return nil }
        return Number(xpc_double_get_value(value))
    }

    public subscript<Number: BinaryFloatingPoint>(index: Int) -> Number? {
        get { self[index, as: Number.self] }
        set {
            let value: xpc_object_t? = newValue.map { xpc_double_create(Double($0)) }
            self[index] = value
        }
    }

    public subscript<Number: BinaryFloatingPoint>(
        index: Int, as type: Number.Type = Number.self, default defaultValue: @autoclosure () -> Number
    ) -> Number {
        self[index, as: type] ?? defaultValue()
    }

    public subscript(index: Int, as type: XPCArray.Type = XPCArray.self) -> XPCArray? {
        guard let value = self[index, as: XPC_TYPE_ARRAY] else { return nil }
        return XPCArray(value)
    }

    public subscript(index: Int) -> XPCArray? {
        get { self[index, as: XPCArray.self] }
        set {
            let value: xpc_object_t? = newValue.map { $0.object }
            self[index] = value
        }
    }

    public subscript(
        index: Int, as type: XPCArray.Type = XPCArray.self, default defaultValue: @autoclosure () -> XPCArray
    ) -> XPCArray {
        self[index, as: type] ?? defaultValue()
    }

    public subscript(index: Int, as type: XPCDictionary.Type = XPCDictionary.self) -> XPCDictionary? {
        guard let value = self[index, as: XPC_TYPE_DICTIONARY] else { return nil }
        return XPCDictionary(value)
    }

    public subscript(index: Int) -> XPCDictionary? {
        get { self[index, as: XPCDictionary.self] }
        set {
            let value: xpc_object_t? = newValue.map { $0.object }
            self[index] = value
        }
    }

    public subscript<Number: BinaryInteger>(index: Int, as type: Number.Type = Number.self) -> Number? {
        if let signed = self[index, as: XPC_TYPE_INT64] {
            return Number(exactly: xpc_int64_get_value(signed))
        }
        if let unsigned = self[index, as: XPC_TYPE_UINT64] {
            return Number(exactly: xpc_uint64_get_value(unsigned))
        }
        return nil
    }

    public subscript<Number: SignedInteger>(index: Int) -> Number? {
        get { self[index, as: Number.self] }
        set {
            let value = newValue.map { xpc_int64_create(Int64($0)) }
            self[index] = value
        }
    }

    public subscript<Number: UnsignedInteger>(index: Int) -> Number? {
        get { self[index, as: Number.self] }
        set {
            let value = newValue.map { xpc_uint64_create(UInt64($0)) }
            self[index] = value
        }
    }
}
