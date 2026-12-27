// Sends log messages at a chosen level.
//
// Used by games and the global os_log overloads.
// Uses the older OSLog handle and the C logger.
//
// Main parts, in order: Logger, global calls, and the call into C.

@_exported import os.log

public struct Logger: @unchecked Sendable {
    @usableFromInline let logObject: OSLog

    public static var disabled: Logger { Logger(.disabled) }

    public init(subsystem: String, category: String) {
        self.init(OSLog(subsystem: subsystem, category: category))
    }

    public init() { self.init(.default) }
    public init(_ logObj: OSLog) { logObject = logObj }

    public func isEnabled(type: OSLogType) -> Bool { logObject.isEnabled(type: type) }
    public func log(_ message: OSLogMessage) { log(level: .default, message) }
    public func log(level: OSLogType, _ message: OSLogMessage) {
        sendLog(message, through: logObject, as: level, from: #dsohandle)
    }
    public func trace(_ message: OSLogMessage) { log(level: .debug, message) }
    public func debug(_ message: OSLogMessage) { log(level: .debug, message) }
    public func info(_ message: OSLogMessage) { log(level: .info, message) }
    public func notice(_ message: OSLogMessage) { log(level: .default, message) }
    public func warning(_ message: OSLogMessage) { log(level: .error, message) }
    public func error(_ message: OSLogMessage) { log(level: .error, message) }
    public func critical(_ message: OSLogMessage) { log(level: .fault, message) }
    public func fault(_ message: OSLogMessage) { log(level: .fault, message) }
}

@_disfavoredOverload @_alwaysEmitIntoClient public func os_log(_ message: OSLogMessage) {
    sendLog(message, through: .default, as: .default, from: #dsohandle)
}

@_disfavoredOverload public func os_log(
    _ logLevel: OSLogType = .default, log logObject: OSLog = .default, _ message: OSLogMessage
) {
    sendLog(message, through: logObject, as: logLevel, from: #dsohandle)
}

public func _checkFormatStringAndBuffer(
    _ message: OSLogMessage, with assertion: (String, UnsafeBufferPointer<UInt8>) -> Void
) {
    withPackedLog(message) { assertion(message.interpolation.formatString, $0) }
}

@usableFromInline func sendLog(
    _ message: OSLogMessage, through log: OSLog, as level: OSLogType, from image: UnsafeRawPointer
) {
    guard log.isEnabled(type: level) else { return }
    message.interpolation.formatString.withCString { format in
        withPackedLog(message) { bytes in
            sendPackedLog(image, Unmanaged.passUnretained(log).toOpaque(), level.rawValue,
                          format, bytes.baseAddress!, UInt32(bytes.count))
        }
    }
}

@_silgen_name("_os_log_impl")
private func sendPackedLog(
    _ image: UnsafeRawPointer, _ log: UnsafeRawPointer, _ level: UInt8,
    _ format: UnsafePointer<CChar>, _ bytes: UnsafePointer<UInt8>, _ count: UInt32
)
