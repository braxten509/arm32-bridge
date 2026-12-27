// A copy of a PCM buffer that nothing can change, and the calls that take or give one.
//
// Used by games that pass sound between tasks.
// Uses AVAudioPCMBuffer for the storage.
//
// Main parts, in order: copying, the read-only buffer, its channels, the mutable buffer's forms, and
// files, players and taps.

@_exported import AVFAudio
import Foundation

private func copyFrames(from source: AVAudioPCMBuffer, into target: AVAudioPCMBuffer) {
    target.frameLength = source.frameLength
    let from = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: source.audioBufferList))
    let into = UnsafeMutableAudioBufferListPointer(target.mutableAudioBufferList)
    for index in 0..<min(from.count, into.count) {
        guard let start = from[index].mData, let end = into[index].mData else { continue }
        memcpy(end, start, Int(min(from[index].mDataByteSize, into[index].mDataByteSize)))
    }
}

/// Makes a buffer of its own holding the same frames.
private func duplicate(of source: AVAudioPCMBuffer) -> AVAudioPCMBuffer {
    let capacity = max(source.frameLength, 1)
    guard let made = AVAudioPCMBuffer(pcmFormat: source.format, frameCapacity: capacity) else {
        preconditionFailure("The sound buffer could not be copied.")
    }
    copyFrames(from: source, into: made)
    return made
}

public struct AVReadOnlyAudioPCMBuffer: @unchecked Sendable {
    fileprivate let storage: AVAudioPCMBuffer

    public init(copying buffer: AVAudioPCMBuffer) {
        storage = duplicate(of: buffer)
    }

    @unsafe public init(unsafeRetaining buffer: sending AVAudioPCMBuffer) {
        storage = buffer
    }

    public init(
        format: AVAudioFormat, frameCapacity: Int,
        initializingWith: (_ audioBufferList: UnsafeMutablePointer<AudioBufferList>) throws -> Void
    ) throws {
        guard let made = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(frameCapacity))
        else {
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(kAudioFormatUnsupportedDataFormatError))
        }
        made.frameLength = made.frameCapacity
        try initializingWith(made.mutableAudioBufferList)
        storage = made
    }

    public var format: AVAudioFormat { storage.format }
    public var frameCapacity: Int { Int(storage.frameCapacity) }
    public var frameLength: Int { Int(storage.frameLength) }
    public var stride: Int { storage.stride }

    public enum ChannelData: ~Escapable {
        case int16(Span<Int16>)
        case int32(Span<Int32>)
        case float(Span<Float>)
    }

    @unsafe public func withUnsafeAudioBufferList<R>(
        _ body: (UnsafePointer<AudioBufferList>) throws -> R
    ) rethrows -> R {
        try withExtendedLifetime(storage) { try body(storage.audioBufferList) }
    }

    #if $Lifetimes
    @_lifetime(borrow self)
    public func channelData(_ index: Int) -> AVReadOnlyAudioPCMBuffer.ChannelData {
        precondition(index >= 0 && index < Int(format.channelCount))
        let count = frameLength * stride
        if let channels = storage.floatChannelData {
            let span = unsafe Span(_unsafeStart: UnsafePointer(channels[index]), count: count)
            return unsafe _overrideLifetime(.float(span), borrowing: self)
        }
        if let channels = storage.int32ChannelData {
            let span = unsafe Span(_unsafeStart: UnsafePointer(channels[index]), count: count)
            return unsafe _overrideLifetime(.int32(span), borrowing: self)
        }
        let channels = storage.int16ChannelData!
        let span = unsafe Span(_unsafeStart: UnsafePointer(channels[index]), count: count)
        return unsafe _overrideLifetime(.int16(span), borrowing: self)
    }
    #endif
}

extension AVAudioPCMBuffer {
    public convenience init(copying readOnlyBuffer: AVReadOnlyAudioPCMBuffer) {
        self.init(copying: readOnlyBuffer.storage)
    }

    public convenience init(copying source: AVAudioPCMBuffer) {
        self.init(pcmFormat: source.format, frameCapacity: max(source.frameLength, 1))!
        copyFrames(from: source, into: self)
    }

    public enum ChannelData: ~Escapable {
        case int16(Span<Int16>)
        case int32(Span<Int32>)
        case float(Span<Float>)
    }

    public enum MutableChannelData: ~Copyable, ~Escapable {
        case int16(MutableSpan<Int16>)
        case int32(MutableSpan<Int32>)
        case float(MutableSpan<Float>)
    }

    @unsafe public func withUnsafeAudioBufferList<R>(
        _ body: (UnsafePointer<AudioBufferList>) throws -> R
    ) rethrows -> R {
        try withExtendedLifetime(self) { try body(audioBufferList) }
    }

    #if $Lifetimes
    @_lifetime(borrow self)
    @unsafe public func channelData(_ index: Int) -> AVAudioPCMBuffer.ChannelData {
        precondition(index >= 0 && index < Int(format.channelCount))
        let count = Int(frameLength) * stride
        if let channels = floatChannelData {
            let span = unsafe Span(_unsafeStart: UnsafePointer(channels[index]), count: count)
            return unsafe _overrideLifetime(.float(span), borrowing: self)
        }
        if let channels = int32ChannelData {
            let span = unsafe Span(_unsafeStart: UnsafePointer(channels[index]), count: count)
            return unsafe _overrideLifetime(.int32(span), borrowing: self)
        }
        let span = unsafe Span(_unsafeStart: UnsafePointer(int16ChannelData![index]), count: count)
        return unsafe _overrideLifetime(.int16(span), borrowing: self)
    }

    @_lifetime(borrow self)
    @unsafe public func mutableChannelData(_ index: Int) -> AVAudioPCMBuffer.MutableChannelData {
        precondition(index >= 0 && index < Int(format.channelCount))
        let count = Int(frameLength) * stride
        if let channels = floatChannelData {
            let span = unsafe MutableSpan(_unsafeStart: channels[index], count: count)
            return unsafe _overrideLifetime(.float(span), borrowing: self)
        }
        if let channels = int32ChannelData {
            let span = unsafe MutableSpan(_unsafeStart: channels[index], count: count)
            return unsafe _overrideLifetime(.int32(span), borrowing: self)
        }
        let span = unsafe MutableSpan(_unsafeStart: int16ChannelData![index], count: count)
        return unsafe _overrideLifetime(.int16(span), borrowing: self)
    }
    #endif
}

extension AVAudioFile {
    public func read(frameCount: AVAudioFrameCount) throws -> AVReadOnlyAudioPCMBuffer {
        guard let buffer = AVAudioPCMBuffer(pcmFormat: processingFormat, frameCapacity: max(frameCount, 1))
        else {
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(kAudioFormatUnsupportedDataFormatError))
        }
        try read(into: buffer, frameCount: frameCount)
        return unsafe AVReadOnlyAudioPCMBuffer(unsafeRetaining: buffer)
    }

    public func write(from buffer: AVReadOnlyAudioPCMBuffer) throws {
        try write(from: buffer.storage)
    }
}

extension AVAudioPlayerNode {
    public func scheduleBuffer(
        _ buffer: AVAudioPCMBuffer, atTime when: AVAudioTime? = nil,
        options: AVAudioPlayerNodeBufferOptions = [],
        completionCallbackType callbackType: AVAudioPlayerNodeCompletionCallbackType,
        completionHandler: (@Sendable () -> Void)?
    ) {
        let done: AVAudioPlayerNodeCompletionHandler? = completionHandler.map { handler in { _ in handler() } }
        scheduleBuffer(
            buffer, at: when, options: options, completionCallbackType: callbackType, completionHandler: done)
    }

    public func scheduleBuffer(
        _ buffer: AVReadOnlyAudioPCMBuffer, atTime when: AVAudioTime? = nil,
        options: AVAudioPlayerNodeBufferOptions = [],
        completionCallbackType callbackType: AVAudioPlayerNodeCompletionCallbackType = .dataConsumed,
        completionHandler: (@Sendable () -> Void)? = nil
    ) {
        let done: AVAudioPlayerNodeCompletionHandler? = completionHandler.map { handler in { _ in handler() } }
        // The player only reads the samples, so it may share the read-only buffer's storage.
        scheduleBuffer(
            buffer.storage, at: when, options: options, completionCallbackType: callbackType,
            completionHandler: done)
    }
}

extension AVAudioNode {
    public func installAudioTap(
        onBus bus: AVAudioNodeBus, bufferSize: AVAudioFrameCount, format: AVAudioFormat?,
        tapProvider: @escaping @Sendable (AVReadOnlyAudioPCMBuffer, AVAudioTime) -> Void
    ) throws {
        guard bus >= 0, bus < numberOfOutputs else {
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(kAudioUnitErr_InvalidElement))
        }
        installTap(onBus: bus, bufferSize: bufferSize, format: format) { buffer, time in
            tapProvider(AVReadOnlyAudioPCMBuffer(copying: buffer), time)
        }
    }
}
