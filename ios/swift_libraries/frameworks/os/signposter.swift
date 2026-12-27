// Sends timing marks and tracks whether an interval is still open.
//
// Used by games that mark events and measure intervals.
// Uses the os signpost calls and the packed log buffer.
//
// Main parts, in order: signposter, interval state, and sending marks.

@_exported import os.signpost

public typealias SignpostMetadata = OSLogMessage

public struct OSSignposter: @unchecked Sendable {
    @usableFromInline let logHandle: OSLog

    public var isEnabled: Bool { logHandle.signpostsEnabled }
    public static var disabled: Self { Self(logHandle: .disabled) }

    public init() { self.init(logHandle: .default) }
    public init(logHandle: OSLog) { self.logHandle = logHandle }
    public init(logger: Logger) { self.init(logHandle: logger.logObject) }
    public init(subsystem: String, category: String) {
        self.init(logHandle: OSLog(subsystem: subsystem, category: category))
    }
    public init(subsystem: String, category: OSLog.Category) {
        self.init(logHandle: OSLog(subsystem: subsystem, category: category))
    }

    public func emitEvent(_ name: StaticString, id: OSSignpostID = .exclusive, _ message: SignpostMetadata) {
        sendMark(.event, name: name, id: id, log: logHandle, message: message)
    }

    public func emitEvent(_ name: StaticString, id: OSSignpostID = .exclusive) {
        emitEvent(name, id: id, "")
    }

    public func beginInterval(
        _ name: StaticString, id: OSSignpostID = .exclusive, _ message: SignpostMetadata
    ) -> OSSignpostIntervalState {
        sendMark(.begin, name: name, id: id, log: logHandle, message: message)
        return OSSignpostIntervalState(id: id)
    }

    public func beginInterval(_ name: StaticString, id: OSSignpostID = .exclusive) -> OSSignpostIntervalState {
        beginInterval(name, id: id, "")
    }

    public func beginAnimationInterval(
        _ name: StaticString, id: OSSignpostID = .exclusive, _ message: SignpostMetadata
    ) -> OSSignpostIntervalState {
        var interpolation = message.interpolation
        interpolation.formatString += interpolation.formatString.isEmpty ? "isAnimation=YES" : " isAnimation=YES"
        return beginInterval(name, id: id, SignpostMetadata(stringInterpolation: interpolation))
    }

    public func beginAnimationInterval(
        _ name: StaticString, id: OSSignpostID = .exclusive
    ) -> OSSignpostIntervalState {
        beginAnimationInterval(name, id: id, "")
    }

    public func endInterval(_ name: StaticString, _ state: OSSignpostIntervalState, _ message: SignpostMetadata) {
        guard isEnabled else { return }
        let finalMessage: SignpostMetadata
        switch checkForErrorAndConsumeState(state: state) {
        case .none:
            finalMessage = message
        case .doubleEnd:
            assertionFailure("[Error] Interval already ended")
            finalMessage = "[Error] Interval already ended"
        }
        sendMark(.end, name: name, id: state.signpostID, log: logHandle, message: finalMessage)
    }

    public func endInterval(_ name: StaticString, _ state: OSSignpostIntervalState) {
        endInterval(name, state, "")
    }

    public func withIntervalSignpost<Result>(
        _ name: StaticString, id: OSSignpostID = .exclusive, _ message: SignpostMetadata,
        around task: () throws -> Result
    ) rethrows -> Result {
        let state = beginInterval(name, id: id, message)
        defer { endInterval(name, state) }
        return try task()
    }

    public func withIntervalSignpost<Result>(
        _ name: StaticString, id: OSSignpostID = .exclusive, around task: () throws -> Result
    ) rethrows -> Result {
        try withIntervalSignpost(name, id: id, "", around: task)
    }

    @inlinable public func makeSignpostID() -> OSSignpostID { OSSignpostID(log: logHandle) }

    @inlinable public func makeSignpostID(from object: AnyObject) -> OSSignpostID {
        OSSignpostID(log: logHandle, object: object)
    }
}

public class OSSignpostIntervalState: Codable, @unchecked Sendable {
    @usableFromInline final let signpostID: OSSignpostID
    private let open: OSAllocatedUnfairLock<Bool>

    @usableFromInline init(id: OSSignpostID, isOpen: Bool = true) {
        signpostID = id
        open = OSAllocatedUnfairLock(initialState: isOpen)
    }

    @inlinable public static func beginState(id: OSSignpostID) -> OSSignpostIntervalState {
        OSSignpostIntervalState(id: id)
    }

    private enum CodingKeys: String, CodingKey { case signpostID, isOpen }

    public required init(from decoder: any Decoder) throws {
        let fields = try decoder.container(keyedBy: CodingKeys.self)
        signpostID = OSSignpostID(try fields.decode(UInt64.self, forKey: .signpostID))
        open = OSAllocatedUnfairLock(initialState: try fields.decode(Bool.self, forKey: .isOpen))
    }

    public func encode(to encoder: any Encoder) throws {
        var fields = encoder.container(keyedBy: CodingKeys.self)
        try fields.encode(signpostID.rawValue, forKey: .signpostID)
        try fields.encode(open.withLock { $0 }, forKey: .isOpen)
    }

    public func _hasValue(id: OSSignpostID, isOpen: Bool) -> Bool {
        signpostID == id && open.withLock { $0 == isOpen }
    }

    fileprivate func close() -> Bool {
        open.withLockUnchecked { state in
            let previous = state
            state = false
            return previous
        }
    }
}

@usableFromInline enum OSSignpostError { case doubleEnd, none }

// An inlined copy of Apple's signposter asks for this before it sends the end of an interval.
@usableFromInline func checkForErrorAndConsumeState(state: OSSignpostIntervalState) -> OSSignpostError {
    state.close() ? .none : .doubleEnd
}

private func sendMark(
    _ type: OSSignpostType, name: StaticString, id: OSSignpostID, log: OSLog, message: SignpostMetadata
) {
    guard log.signpostsEnabled, id != .invalid, id != .null else { return }
    name.withUTF8Buffer { nameBytes in
        let characters = UnsafeRawPointer(nameBytes.baseAddress!).assumingMemoryBound(to: CChar.self)
        message.interpolation.formatString.withCString { format in
            withPackedLog(message) { bytes in
                sendPackedMark(#dsohandle, Unmanaged.passUnretained(log).toOpaque(), type.rawValue,
                               id.rawValue, characters, format, bytes.baseAddress!, UInt32(bytes.count))
            }
        }
    }
}

@_silgen_name("_os_signpost_emit_with_name_impl")
private func sendPackedMark(
    _ image: UnsafeRawPointer, _ log: UnsafeRawPointer, _ type: UInt8, _ id: UInt64,
    _ name: UnsafePointer<CChar>, _ format: UnsafePointer<CChar>, _ bytes: UnsafePointer<UInt8>, _ count: UInt32
)
