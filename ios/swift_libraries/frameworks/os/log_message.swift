// Packs interpolated log values for the system logger.
//
// Used by Logger, signposts, and games that build their own log messages.
// Uses Objective-C objects and the system logger's two-byte argument headers.
//
// Main parts, in order: message, interpolation, and byte storage.

import ObjectiveC

public var maxOSLogArgumentCount: UInt8 { 48 }

@frozen public struct OSLogMessage: ExpressibleByStringInterpolation, ExpressibleByStringLiteral {
    public let interpolation: OSLogInterpolation

    @inlinable public init(stringInterpolation: OSLogInterpolation) {
        interpolation = stringInterpolation
    }

    @inlinable public init(stringLiteral value: String) {
        var builder = OSLogInterpolation(literalCapacity: value.utf8.count, interpolationCount: 0)
        builder.appendLiteral(value)
        interpolation = builder
    }

    @inlinable public var bufferSize: Int { 2 + interpolation.totalBytesForSerializingArguments }
}

@frozen public struct OSLogInterpolation: StringInterpolationProtocol {
    @usableFromInline var formatString: String
    @usableFromInline var arguments: OSLogArguments
    @usableFromInline enum ArgumentType: Hashable {
        case scalar, count, string, pointer, object, mask

        @usableFromInline var rawValue: UInt8 {
            switch self {
            case .scalar: return 0
            case .count: return 1
            case .string: return 2
            case .pointer: return 3
            case .object: return 4
            case .mask: return 7
            }
        }
    }

    @usableFromInline var preamble: UInt8
    @usableFromInline var argumentCount: UInt8
    @usableFromInline var totalBytesForSerializingArguments: Int
    @usableFromInline var stringArgumentCount: Int
    @usableFromInline var objectArgumentCount: Int

    public init(literalCapacity: Int, interpolationCount: Int) {
        formatString = ""
        arguments = OSLogArguments()
        preamble = 0
        argumentCount = 0
        totalBytesForSerializingArguments = 0
        stringArgumentCount = 0
        objectArgumentCount = 0
    }

    public mutating func appendLiteral(_ literal: String) {
        formatString += literal.percentEscapedString
    }

    @usableFromInline func getArgumentHeader(privacy: OSLogPrivacy, type: ArgumentType) -> UInt8 {
        (type.rawValue << 4) | privacy.argumentFlag
    }

    @usableFromInline func getUpdatedPreamble(privacy: OSLogPrivacy, isScalar: Bool) -> UInt8 {
        preamble | (privacy.isAtleastPrivate ? 1 : 0) | (isScalar && !privacy.hasMask ? 0 : 2)
    }

    // The names below are the ones an inlined copy of Apple's interpolation asks for.
    @usableFromInline var privateBitMask: UInt8 { 1 }
    @usableFromInline var nonScalarBitMask: UInt8 { 2 }

    @usableFromInline mutating func addIntHeaders(_ privacy: OSLogPrivacy, _ byteCount: Int) {
        addHeaders(.scalar, byteCount: byteCount, privacy: privacy)
    }

    @usableFromInline mutating func addDoubleHeaders(_ privacy: OSLogPrivacy) {
        addHeaders(.scalar, byteCount: MemoryLayout<Double>.size, privacy: privacy)
    }

    @usableFromInline mutating func addStringHeaders(_ privacy: OSLogPrivacy) {
        addHeaders(.string, byteCount: MemoryLayout<UInt>.size, privacy: privacy)
    }

    @usableFromInline mutating func addNSObjectHeaders(_ privacy: OSLogPrivacy) {
        addHeaders(.object, byteCount: MemoryLayout<UInt>.size, privacy: privacy)
    }

    @usableFromInline mutating func addPointerHeaders(_ privacy: OSLogPrivacy) {
        addHeaders(.pointer, byteCount: MemoryLayout<UInt>.size, privacy: privacy)
    }

    private mutating func addHeaders(_ type: ArgumentType, byteCount: Int, privacy: OSLogPrivacy) {
        arguments.append(getArgumentHeader(privacy: privacy, type: type))
        arguments.append(UInt8(byteCount))
        totalBytesForSerializingArguments += byteCount + 2
        preamble = getUpdatedPreamble(privacy: privacy, isScalar: type == .scalar)
    }

    @usableFromInline mutating func appendPrecisionAlignCount(
        _ count: @escaping () -> Int, _ argumentHeader: UInt8
    ) {
        arguments.append(argumentHeader)
        arguments.append(4)
        totalBytesForSerializingArguments += 6
        arguments.append({ Int32(truncatingIfNeeded: count()) })
        argumentCount += 1
    }

    @usableFromInline mutating func appendMaskArgument(_ privacy: OSLogPrivacy) {
        guard privacy.hasMask else { return }
        arguments.append(getArgumentHeader(privacy: .auto, type: .mask))
        arguments.append(8)
        totalBytesForSerializingArguments += 10
        let mask = privacy.maskValue
        arguments.append({ mask })
        argumentCount += 1
    }
}

extension String {
    @usableFromInline var percentEscapedString: String {
        split(separator: "%", omittingEmptySubsequences: false).joined(separator: "%%")
    }
}

@usableFromInline typealias ByteBufferPointer = UnsafeMutablePointer<UInt8>
@usableFromInline typealias ObjectStorage<Value> = UnsafeMutablePointer<Value>?
@usableFromInline typealias ArgumentClosures =
    [(inout ByteBufferPointer, inout ObjectStorage<NSObject?>, inout ObjectStorage<Any>) -> Void]

@frozen @usableFromInline struct OSLogArguments {
    @usableFromInline var argumentClosures: ArgumentClosures

    @usableFromInline init() { argumentClosures = [] }

    @usableFromInline mutating func append(_ header: UInt8) {
        argumentClosures.append { position, _, _ in
            position.pointee = header
            position += 1
        }
    }

    @usableFromInline mutating func append(_ value: @escaping () -> Double) {
        argumentClosures.append { position, _, _ in writeLogBytes(value(), to: &position) }
    }

    @usableFromInline mutating func append<Number: FixedWidthInteger>(_ value: @escaping () -> Number) {
        argumentClosures.append { position, _, _ in writeLogBytes(value(), to: &position) }
    }

    @usableFromInline mutating func append(_ value: @escaping () -> UnsafeRawPointer) {
        argumentClosures.append { position, _, _ in writeLogBytes(UInt(bitPattern: value()), to: &position) }
    }

    @usableFromInline mutating func append(_ value: @escaping () -> NSObject?) {
        argumentClosures.append { position, storage, _ in
            let object = value()
            let address = object.map { UInt(bitPattern: Unmanaged.passUnretained($0).toOpaque()) } ?? 0
            writeLogBytes(address, to: &position)
            keepLogValue(object, in: &storage)
        }
    }
}

func writeLogBytes<Value>(_ value: Value, to position: inout ByteBufferPointer) {
    withUnsafeBytes(of: value) { bytes in
        UnsafeMutableRawPointer(position).copyMemory(from: bytes.baseAddress!, byteCount: bytes.count)
        position += bytes.count
    }
}

func keepLogValue<Value>(_ value: Value, in storage: inout ObjectStorage<Value>) {
    if let pointer = storage {
        pointer.initialize(to: value)
        storage = pointer + 1
    }
}

@usableFromInline func withPackedLog<Result>(
    _ message: OSLogMessage, _ body: (UnsafeBufferPointer<UInt8>) throws -> Result
) rethrows -> Result {
    let interpolation = message.interpolation
    let bytes = ByteBufferPointer.allocate(capacity: message.bufferSize)
    let objectCount = interpolation.objectArgumentCount
    let stringCount = interpolation.stringArgumentCount
    let objects = objectCount == 0 ? nil : UnsafeMutablePointer<NSObject?>.allocate(capacity: objectCount)
    let strings = stringCount == 0 ? nil : UnsafeMutablePointer<Any>.allocate(capacity: stringCount)
    defer {
        objects?.deinitialize(count: objectCount)
        objects?.deallocate()
        strings?.deinitialize(count: stringCount)
        strings?.deallocate()
        bytes.deallocate()
    }

    bytes[0] = interpolation.preamble
    bytes[1] = interpolation.argumentCount
    var position = bytes + 2
    var objectPosition = objects
    var stringPosition = strings
    for write in interpolation.arguments.argumentClosures {
        write(&position, &objectPosition, &stringPosition)
    }
    return try body(UnsafeBufferPointer(start: bytes, count: message.bufferSize))
}
