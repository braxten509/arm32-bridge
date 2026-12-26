// Records errors and events reported by the view library.
//
// Used by SwiftUI callers that diagnose update problems.
// Uses the system log and the caller's file and line.
//
// Main parts, in order: log channels and message helpers.

import os

extension Log {
    @usableFromInline
    package static let eventDebuggingLog = OSLog(subsystem: "com.apple.SwiftUI", category: "Events")
    @usableFromInline
    package static let internalErrorsLog = OSLog(subsystem: "com.apple.SwiftUI", category: "Internal Errors")

    @usableFromInline
    package static func log(_ message: @autoclosure () -> String) {
        os_log("%{public}@", log: internalErrorsLog, type: .error, message())
    }

    @usableFromInline
    package static func log(_ message: @autoclosure () -> String, unless condition: @autoclosure () -> Bool) {
        if !condition() { log(message()) }
    }

    @usableFromInline
    package static func log(
        _ message: @autoclosure () -> String, unless condition: @autoclosure () -> Bool, file: StaticString
    ) {
        if !condition() { log("\(file): \(message())") }
    }

    @usableFromInline
    package static func log(
        _ message: @autoclosure () -> String, unless condition: @autoclosure () -> Bool, file: StaticString, line: UInt
    ) {
        if !condition() { log("\(file):\(line): \(message())") }
    }
}

extension OSLog {
    @usableFromInline
    internal static let runtimeIssuesLog = Log.runtimeIssuesLog
}
