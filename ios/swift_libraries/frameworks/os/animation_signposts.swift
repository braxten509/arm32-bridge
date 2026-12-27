// Marks the start of an animation in the signpost stream.
//
// Used by games that time their animations with the older signpost calls.
// Uses the older overlay's C bridge for a format and its argument list.
//
// Main parts, in order: the animation format, the start mark, and the public calls.

import Darwin
import _SwiftOSOverlayShims
@_exported import os.signpost

public enum AnimationFormatString {
    @usableFromInline static func constructOSLogInterpolation(_ formatString: String) -> OSLogInterpolation {
        var builder = OSLogInterpolation(literalCapacity: 1, interpolationCount: 0)
        builder.formatString += formatString
        builder.formatString += " isAnimation=YES"
        return builder
    }

    @frozen public struct OSLogMessage: ExpressibleByStringLiteral {
        @usableFromInline var formatStringPointer: UnsafePointer<CChar>

        public init(stringLiteral value: String) {
            let text = AnimationFormatString.constructOSLogInterpolation(value).formatString
            // The logger keeps the pointer, so this copy lasts as long as the program.
            formatStringPointer = UnsafePointer(strdup(text)!)
        }
    }
}

public enum OSSignpostAnimationBegin { case animationBegin }

@usableFromInline func animationBeginSignpostHelper(
    dso: UnsafeRawPointer, log: OSLog, name: StaticString, signpostID: OSSignpostID,
    formatStringPointer: UnsafePointer<CChar>, arguments: [any CVarArg]
) {
    guard log.signpostsEnabled, signpostID != .invalid, signpostID != .null else { return }
    let returnAddress = _swift_os_log_return_address()
    name.withUTF8Buffer { nameBytes in
        let characters = UnsafeRawPointer(nameBytes.baseAddress!).assumingMemoryBound(to: CChar.self)
        withVaList(arguments) { list in
            _swift_os_signpost_with_format(dso, returnAddress, log, .begin, characters,
                                           signpostID.rawValue, formatStringPointer, list)
        }
    }
}

public func os_signpost(
    _ animationBegin: OSSignpostAnimationBegin, dso: UnsafeRawPointer = #dsohandle, log: OSLog,
    name: StaticString, signpostID: OSSignpostID = .exclusive,
    _ format: AnimationFormatString.OSLogMessage, _ arguments: any CVarArg...
) {
    animationBeginSignpostHelper(
        dso: dso, log: log, name: name, signpostID: signpostID,
        formatStringPointer: format.formatStringPointer, arguments: arguments)
}

public func os_signpost(
    _ animationBegin: OSSignpostAnimationBegin, dso: UnsafeRawPointer = #dsohandle, log: OSLog,
    name: StaticString, signpostID: OSSignpostID = .exclusive
) {
    let format: AnimationFormatString.OSLogMessage = ""
    animationBeginSignpostHelper(
        dso: dso, log: log, name: name, signpostID: signpostID,
        formatStringPointer: format.formatStringPointer, arguments: [])
}
