// A session's answers as they are awaited, and the parts a signature is cut into.
//
// Used by programs that match sounds with `async` calls rather than a delegate.
// Uses our ShazamKit's `gamebridgeSetWatcher:`, which keeps the program's delegate in place, and
// `gamebridgeSliceFrom:duration:`.
//
// Main parts, in order: results, the listener behind them, the session's calls, signature slices.

@_exported import ShazamKit
import Foundation
import ObjectiveC

extension SHSession {
    @frozen public enum Result: Sendable {
        case match(SHMatch)
        case noMatch(SHSignature)
        case error(any Error, SHSignature)
    }

    public struct Results: AsyncSequence, Sendable {
        public typealias Element = SHSession.Result

        let listener: SessionListener
        // What starts the recording behind a managed session's results.
        let start: (@Sendable () -> Void)?

        public func makeAsyncIterator() -> Iterator {
            let iterator = Iterator(answers: listener.answers().makeAsyncIterator())
            start?()
            return iterator
        }

        public struct Iterator: AsyncIteratorProtocol {
            public typealias Element = SHSession.Result

            var answers: AsyncStream<SHSession.Result>.Iterator

            public mutating func next() async -> Element? { return await answers.next() }
        }
    }
}

@objc private protocol WatchedSession {
    @objc(gamebridgeSetWatcher:) func setWatcher(_ watcher: AnyObject?)
}

private var listenerKey: UInt8 = 0
private let listenerLock = NSLock()

final class SessionListener: NSObject, SHSessionDelegate, @unchecked Sendable {
    private let lock = NSLock()
    private var waiting: [(SHSignature, CheckedContinuation<SHSession.Result, Never>)] = []
    private var streams: [UUID: AsyncStream<SHSession.Result>.Continuation] = [:]

    static func of(_ session: SHSession) -> SessionListener {
        listenerLock.lock()
        defer { listenerLock.unlock() }
        if let known = objc_getAssociatedObject(session, &listenerKey) as? SessionListener {
            return known
        }
        let made = SessionListener()
        objc_setAssociatedObject(session, &listenerKey, made, .OBJC_ASSOCIATION_RETAIN)
        unsafeBitCast(session, to: WatchedSession.self).setWatcher(made)
        return made
    }

    func answers() -> AsyncStream<SHSession.Result> {
        let name = UUID()
        return AsyncStream { continuation in
            lock.lock()
            streams[name] = continuation
            lock.unlock()
            continuation.onTermination = { [weak self] _ in self?.forget(name) }
        }
    }

    private func forget(_ name: UUID) {
        lock.lock()
        streams[name] = nil
        lock.unlock()
    }

    func wait(for signature: SHSignature, _ continuation: CheckedContinuation<SHSession.Result, Never>) {
        lock.lock()
        waiting.append((signature, continuation))
        lock.unlock()
    }

    // Ends every stream, for a recording that was called off.
    func finish() {
        lock.lock()
        let open = streams.values
        streams = [:]
        lock.unlock()
        for stream in open { stream.finish() }
    }

    private func tell(_ result: SHSession.Result, of signature: SHSignature) {
        lock.lock()
        let found = waiting.firstIndex { $0.0 === signature }
        let waiter = found.map { waiting.remove(at: $0).1 }
        let open = Array(streams.values)
        lock.unlock()
        waiter?.resume(returning: result)
        for stream in open { stream.yield(result) }
    }

    func session(_ session: SHSession, didFind match: SHMatch) {
        tell(.match(match), of: match.querySignature)
    }

    func session(_ session: SHSession, didNotFindMatchFor signature: SHSignature, error: (any Error)?) {
        // A catalog of the program's own was searched; Shazam's online one cannot be.
        if let error = error, !(session.catalog is SHCustomCatalog) {
            tell(.error(error, signature), of: signature)
        } else {
            tell(.noMatch(signature), of: signature)
        }
    }
}

extension SHSession {
    public var results: SHSession.Results {
        return Results(listener: SessionListener.of(self), start: nil)
    }

    public func result(from signature: SHSignature) async -> SHSession.Result {
        let listener = SessionListener.of(self)
        return await withCheckedContinuation { continuation in
            listener.wait(for: signature, continuation)
            match(signature)
        }
    }
}

@objc private protocol SlicedSignature {
    @objc(gamebridgeSliceFrom:duration:) func slice(from start: Double, duration: Double) -> SHSignature?
}

extension SHSignature {
    public struct Slices: AsyncSequence, Sendable {
        public typealias Element = SHSignature

        let signature: SHSignature
        let start: TimeInterval
        let duration: TimeInterval
        let stride: TimeInterval

        public func makeAsyncIterator() -> Iterator {
            return Iterator(slices: self, position: start)
        }

        public struct Iterator: AsyncIteratorProtocol {
            public typealias Element = SHSignature

            let slices: Slices
            var position: TimeInterval

            public mutating func next() async throws -> Element? {
                try Task.checkCancellation()
                guard position < slices.signature.duration else { return nil }
                let whole = unsafeBitCast(slices.signature, to: SlicedSignature.self)
                guard let part = whole.slice(from: position, duration: slices.duration) else { return nil }
                position += slices.stride
                return part
            }
        }
    }

    public func slices(
        from start: TimeInterval, duration: TimeInterval, stride: TimeInterval? = nil
    ) throws -> SHSignature.Slices {
        let step = stride ?? duration
        guard start >= 0, start < self.duration, duration > 0, step > 0 else {
            // `SHErrorCodeSignatureDurationInvalid`.
            throw NSError(domain: SHErrorDomain, code: 201)
        }
        return Slices(signature: self, start: start, duration: duration, stride: step)
    }
}
