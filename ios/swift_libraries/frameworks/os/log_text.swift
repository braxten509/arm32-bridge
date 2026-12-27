// Packs text and references used in log messages.
//
// Used by interpolated log messages.
// Uses owned C strings and keeps objects alive until the logger finishes.
//
// Main parts, in order: strings, object and error values, and raw buffers.

import ObjectiveC

extension OSLogInterpolation {
    public mutating func appendInterpolation(
        _ argumentString: @autoclosure @escaping () -> String,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto
    ) {
        appendText(argumentString, align: align, privacy: privacy, attributes: "")
    }

    @_alwaysEmitIntoClient public mutating func appendInterpolation(
        _ argumentString: @autoclosure @escaping () -> String,
        align: OSLogStringAlignment = .none, privacy: OSLogPrivacy = .auto, attributes: String
    ) {
        appendText(argumentString, align: align, privacy: privacy, attributes: attributes)
    }

    @usableFromInline mutating func appendText(
        _ text: @escaping () -> String, align: OSLogStringAlignment, privacy: OSLogPrivacy, attributes: String
    ) {
        guard argumentCount < maxOSLogArgumentCount else { return }
        formatString += "%" + logTags(privacy, attributes: attributes) + align.modifier + "s"
        appendMaskArgument(privacy)
        if let columns = align.minimumColumnWidth { appendAlignmentArgument(columns) }
        addStringHeaders(privacy)
        arguments.append(text)
        argumentCount += 1
        stringArgumentCount += 1
    }

    @_disfavoredOverload public mutating func appendInterpolation<Value: CustomStringConvertible>(
        _ value: @autoclosure @escaping () -> Value, align: OSLogStringAlignment = .none,
        privacy: OSLogPrivacy = .auto
    ) {
        appendText({ value().description }, align: align, privacy: privacy, attributes: "")
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public mutating func appendInterpolation<Value: CustomStringConvertible>(
        _ value: @autoclosure @escaping () -> Value, align: OSLogStringAlignment = .none,
        privacy: OSLogPrivacy = .auto, attributes: String
    ) {
        appendText({ value().description }, align: align, privacy: privacy, attributes: attributes)
    }

    public mutating func appendInterpolation(
        _ value: @autoclosure @escaping () -> any Any.Type, align: OSLogStringAlignment = .none,
        privacy: OSLogPrivacy = .auto
    ) {
        appendText({ _typeName(value(), qualified: false) }, align: align, privacy: privacy, attributes: "")
    }

    @_alwaysEmitIntoClient public mutating func appendInterpolation(
        _ value: @autoclosure @escaping () -> any Any.Type, align: OSLogStringAlignment = .none,
        privacy: OSLogPrivacy = .auto, attributes: String
    ) {
        appendText({ _typeName(value(), qualified: false) }, align: align, privacy: privacy, attributes: attributes)
    }

    public mutating func appendInterpolation(
        _ argumentObject: @autoclosure @escaping () -> NSObject, privacy: OSLogPrivacy = .auto
    ) {
        appendObject({ argumentObject() }, privacy: privacy, attributes: "")
    }

    @_alwaysEmitIntoClient public mutating func appendInterpolation(
        _ argumentObject: @autoclosure @escaping () -> NSObject, privacy: OSLogPrivacy = .auto,
        attributes: String
    ) {
        appendObject({ argumentObject() }, privacy: privacy, attributes: attributes)
    }

    @_alwaysEmitIntoClient public mutating func appendInterpolation(
        _ object: @autoclosure @escaping () -> NSObject?, privacy: OSLogPrivacy = .auto,
        attributes: String = ""
    ) {
        appendObject(object, privacy: privacy, attributes: attributes)
    }

    @usableFromInline mutating func appendObject(
        _ object: @escaping () -> NSObject?, privacy: OSLogPrivacy, attributes: String
    ) {
        guard argumentCount < maxOSLogArgumentCount else { return }
        formatString += "%" + logTags(privacy, attributes: attributes) + "@"
        appendMaskArgument(privacy)
        addNSObjectHeaders(privacy)
        arguments.append(object)
        argumentCount += 1
        objectArgumentCount += 1
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public mutating func appendInterpolation(
        _ error: @autoclosure @escaping () -> any Error, privacy: OSLogPrivacy = .auto, attributes: String = ""
    ) {
        appendObject({ logErrorObject(error()) }, privacy: privacy, attributes: attributes)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public mutating func appendInterpolation(
        _ error: @autoclosure @escaping () -> (any Error)?, privacy: OSLogPrivacy = .auto, attributes: String = ""
    ) {
        appendObject({ error().map(logErrorObject) }, privacy: privacy, attributes: attributes)
    }

    public mutating func appendInterpolation(
        _ pointer: @autoclosure @escaping () -> UnsafeRawBufferPointer,
        format: OSLogPointerFormat = .none,
        privacy: OSLogPrivacy = .auto
    ) {
        appendPointer({ pointer().baseAddress }, count: { pointer().count },
                      format: format, privacy: privacy, attributes: "")
    }

    @_alwaysEmitIntoClient public mutating func appendInterpolation(
        _ pointer: @autoclosure @escaping () -> UnsafeRawBufferPointer,
        format: OSLogPointerFormat = .none,
        privacy: OSLogPrivacy = .auto, attributes: String
    ) {
        appendPointer({ pointer().baseAddress }, count: { pointer().count },
                      format: format, privacy: privacy, attributes: attributes)
    }

    public mutating func appendInterpolation(
        _ pointer: @autoclosure @escaping () -> UnsafeRawPointer,
        bytes: @autoclosure @escaping () -> Int, format: OSLogPointerFormat = .none,
        privacy: OSLogPrivacy = .auto
    ) {
        appendPointer({ pointer() }, count: bytes,
                      format: format, privacy: privacy, attributes: "")
    }

    @_alwaysEmitIntoClient public mutating func appendInterpolation(
        _ pointer: @autoclosure @escaping () -> UnsafeRawPointer,
        bytes: @autoclosure @escaping () -> Int, format: OSLogPointerFormat = .none,
        privacy: OSLogPrivacy = .auto, attributes: String
    ) {
        appendPointer({ pointer() }, count: bytes,
                      format: format, privacy: privacy, attributes: attributes)
    }

    @usableFromInline mutating func appendPointer(
        _ pointer: @escaping () -> UnsafeRawPointer?, count: @escaping () -> Int,
        format: OSLogPointerFormat, privacy: OSLogPrivacy, attributes: String
    ) {
        guard argumentCount < maxOSLogArgumentCount else { return }
        let tags = [format.tag, attributes].filter { !$0.isEmpty }.joined(separator: ",")
        formatString += "%" + logTags(privacy, attributes: tags) + ".*P"
        appendMaskArgument(privacy)
        appendPrecisionArgument(count)
        addPointerHeaders(privacy)
        // An empty buffer has no address, so this cannot use the pointer form of `append`.
        arguments.argumentClosures.append { position, _, _ in
            writeLogBytes(UInt(bitPattern: pointer()), to: &position)
        }
        argumentCount += 1
    }
}

extension OSLogArguments {
    @usableFromInline mutating func append(_ value: @escaping () -> String) {
        argumentClosures.append { position, _, storage in
            let owner = LogStringOwner(value())
            writeLogBytes(UInt(bitPattern: owner.pointer), to: &position)
            keepLogValue(owner as Any, in: &storage)
        }
    }
}

public enum OSLogPointerFormat: Hashable {
    case ipv6Address, timeval, timespec, uuid, sockaddr, none

    var tag: String {
        switch self {
        case .ipv6Address: return "network:in6_addr"
        case .timeval: return "timeval"
        case .timespec: return "timespec"
        case .uuid: return "uuid_t"
        case .sockaddr: return "network:sockaddr"
        case .none: return ""
        }
    }
}

@usableFromInline func logErrorObject(_ error: any Error) -> NSObject {
    unsafeBitCast(_bridgeErrorToNSError(error), to: NSObject.self)
}

private final class LogStringOwner {
    let pointer: UnsafeMutablePointer<CChar>

    init(_ string: String) {
        let bytes = string.utf8CString
        pointer = .allocate(capacity: bytes.count)
        bytes.withUnsafeBufferPointer { source in
            pointer.initialize(from: source.baseAddress!, count: source.count)
        }
    }

    deinit { pointer.deallocate() }
}
