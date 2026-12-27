// The waiting (`async`) calls of `URLSession`: whole answers, uploads, downloads to a file, and answers byte by byte.
//
// Used by: programs, `URL.resourceBytes`. Uses: the session's tasks with their handlers, `_AsyncBytesBuffer`.
// Main parts, in order: running one task until it ends, the calls that use it, `AsyncBytes`, and `ByteListener`, which
//   hears about a task whose bytes are read as they come and passes everything else on to the caller's own delegate.

/// Starts a task, waits for its answer and stops it when the waiting work is cancelled.
private final class TaskRun : @unchecked Sendable {
    private let lock = NSLock()
    private var task: URLSessionTask?
    private var isCancelled = false

    static func wait<Value>(
        _ delegate: (any URLSessionTaskDelegate)?,
        _ make: (@escaping @Sendable (Value?, URLResponse?, (any Error)?) -> Void) -> URLSessionTask
    ) async throws -> (Value, URLResponse) {
        let run = TaskRun()
        return try await withTaskCancellationHandler {
            try Task.checkCancellation()
            return try await withCheckedThrowingContinuation { waiting in
                nonisolated(unsafe) let waiting = waiting
                let task = make { value, response, error in
                    if let error {
                        waiting.resume(throwing: error)
                    } else if let value, let response {
                        waiting.resume(returning: (value, response))
                    } else {
                        waiting.resume(throwing: URLError(.badServerResponse))
                    }
                }
                if let delegate { task.delegate = delegate }
                run.start(task)
            }
        } onCancel: {
            run.cancel()
        }
    }

    func start(_ made: URLSessionTask) {
        lock.lock()
        task = made
        let stopped = isCancelled
        lock.unlock()
        if stopped { made.cancel() }
        made.resume()
    }

    func cancel() {
        lock.lock()
        isCancelled = true
        let running = task
        lock.unlock()
        running?.cancel()
    }
}

extension URLSession {
    public func data(
        for request: URLRequest, delegate: (any URLSessionTaskDelegate)? = nil
    ) async throws -> (Data, URLResponse) {
        try await TaskRun.wait(delegate) { dataTask(with: request, completionHandler: $0) }
    }

    public func data(from url: URL, delegate: (any URLSessionTaskDelegate)? = nil) async throws -> (Data, URLResponse) {
        try await TaskRun.wait(delegate) { dataTask(with: url, completionHandler: $0) }
    }

    public func upload(
        for request: URLRequest, fromFile fileURL: URL, delegate: (any URLSessionTaskDelegate)? = nil
    ) async throws -> (Data, URLResponse) {
        try await TaskRun.wait(delegate) { uploadTask(with: request, fromFile: fileURL, completionHandler: $0) }
    }

    public func upload(
        for request: URLRequest, from bodyData: Data, delegate: (any URLSessionTaskDelegate)? = nil
    ) async throws -> (Data, URLResponse) {
        try await TaskRun.wait(delegate) { uploadTask(with: request, from: bodyData, completionHandler: $0) }
    }

    public func download(
        for request: URLRequest, delegate: (any URLSessionTaskDelegate)? = nil
    ) async throws -> (URL, URLResponse) {
        try await TaskRun.wait(delegate) { downloadTask(with: request, completionHandler: Self.keeping($0)) }
    }

    public func download(
        from url: URL, delegate: (any URLSessionTaskDelegate)? = nil
    ) async throws -> (URL, URLResponse) {
        try await TaskRun.wait(delegate) { downloadTask(with: url, completionHandler: Self.keeping($0)) }
    }

    public func download(
        resumeFrom resumeData: Data, delegate: (any URLSessionTaskDelegate)? = nil
    ) async throws -> (URL, URLResponse) {
        try await TaskRun.wait(delegate) {
            downloadTask(withResumeData: resumeData, completionHandler: Self.keeping($0))
        }
    }

    /// A download's file goes away once its handler returns, so it is moved to a name of its own for the waiting work.
    private static func keeping(
        _ done: @escaping @Sendable (URL?, URLResponse?, (any Error)?) -> Void
    ) -> @Sendable (URL?, URLResponse?, (any Error)?) -> Void {
        { file, response, error in
            guard let file, error == nil else { return done(nil, response, error) }
            let kept = file.deletingLastPathComponent().appendingPathComponent(
                "CFNetworkDownload_\(UUID().uuidString).tmp"
            )
            do {
                try FileManager.default.moveItem(at: file, to: kept)
                done(kept, response, nil)
            } catch {
                done(nil, response, error)
            }
        }
    }

    // MARK: Bytes

    /// The bytes of an answer, as they come.
    public struct AsyncBytes : AsyncSequence, Sendable {
        let listener: ByteListener

        public var task: URLSessionDataTask { listener.task }

        public typealias Element = UInt8
        public typealias AsyncIterator = URLSession.AsyncBytes.Iterator

        @frozen public struct Iterator : AsyncIteratorProtocol, Sendable {
            public typealias Element = UInt8
            @usableFromInline
            internal var buffer: _AsyncBytesBuffer

            init(_ listener: ByteListener) {
                buffer = _AsyncBytesBuffer(capacity: 16 * 1024) { try await listener.fill($0) }
            }

            @inlinable @inline(__always) public mutating func next() async throws -> UInt8? {
                return try await buffer.next()
            }
        }

        public __consuming func makeAsyncIterator() -> Iterator { Iterator(listener) }
    }

    public func bytes(
        for request: URLRequest, delegate: (any URLSessionTaskDelegate)? = nil
    ) async throws -> (AsyncBytes, URLResponse) {
        try await ByteListener.open(dataTask(with: request), delegate)
    }

    public func bytes(
        from url: URL, delegate: (any URLSessionTaskDelegate)? = nil
    ) async throws -> (AsyncBytes, URLResponse) {
        try await ByteListener.open(dataTask(with: url), delegate)
    }
}

/// Collects a task's bytes until they are asked for.
final class ByteListener : NSObject, URLSessionDataDelegate, @unchecked Sendable {
    /// Reading stops for a while when this many bytes wait.
    private static let most = 1 << 20

    let task: URLSessionDataTask
    private let other: (any URLSessionTaskDelegate)?
    private let lock = NSLock()
    private var opening: CheckedContinuation<URLResponse, any Error>?
    private var reading: CheckedContinuation<Void, any Error>?
    private var ready = Data()
    private var isDone = false
    private var isPaused = false
    private var failure: (any Error)?

    private init(_ task: URLSessionDataTask, _ other: (any URLSessionTaskDelegate)?) {
        self.task = task
        self.other = other
    }

    static func open(
        _ task: URLSessionDataTask, _ delegate: (any URLSessionTaskDelegate)?
    ) async throws -> (URLSession.AsyncBytes, URLResponse) {
        let listener = ByteListener(task, delegate)
        task.delegate = listener
        let response = try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { waiting in
                listener.opening = waiting
                task.resume()
            }
        } onCancel: {
            task.cancel()
        }
        return (URLSession.AsyncBytes(listener: listener), response)
    }

    private func locked<Value>(_ work: () throws -> Value) rethrows -> Value {
        lock.lock()
        defer { lock.unlock() }
        return try work()
    }

    /// Moves waiting bytes into `memory`; none means the answer ended.
    func fill(_ memory: UnsafeMutableRawBufferPointer) async throws -> Int {
        while true {
            let count: Int? = try locked {
                if !ready.isEmpty {
                    let count = min(ready.count, memory.count)
                    ready.copyBytes(to: memory, count: count)
                    ready = count == ready.count ? Data() : Data(ready.dropFirst(count))
                    if isPaused, ready.count < Self.most / 2 {
                        isPaused = false
                        task.resume()
                    }
                    return count
                }
                if let failure { throw failure }
                return isDone ? 0 : nil
            }
            if let count { return count }
            try await withTaskCancellationHandler {
                try await withCheckedThrowingContinuation { (waiting: CheckedContinuation<Void, any Error>) in
                    let now = locked {
                        if !ready.isEmpty || isDone { return true }
                        reading = waiting
                        return false
                    }
                    if now { waiting.resume() }
                }
            } onCancel: {
                task.cancel()
            }
        }
    }

    // MARK: What the session tells

    func urlSession(
        _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
        completionHandler: @escaping @Sendable (URLSession.ResponseDisposition) -> Void
    ) {
        let waiting = locked {
            defer { opening = nil }
            return opening
        }
        completionHandler(.allow)
        waiting?.resume(returning: response)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        let waiting = locked {
            ready.append(data)
            if ready.count > Self.most, !isPaused {
                isPaused = true
                task.suspend()
            }
            defer { reading = nil }
            return reading
        }
        waiting?.resume()
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
        let (first, next) = locked {
            isDone = true
            failure = error
            defer { (opening, reading) = (nil, nil) }
            return (opening, reading)
        }
        first?.resume(throwing: error ?? URLError(.badServerResponse))
        next?.resume()
        other?.urlSession?(session, task: task, didCompleteWithError: error)
    }

    func urlSession(
        _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping @Sendable (URLRequest?) -> Void
    ) {
        if other?.urlSession?(
            session, task: task, willPerformHTTPRedirection: response, newRequest: request,
            completionHandler: completionHandler
        ) == nil
        {
            completionHandler(request)
        }
    }

    func urlSession(
        _ session: URLSession, task: URLSessionTask, didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping @Sendable (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        if other?.urlSession?(session, task: task, didReceive: challenge, completionHandler: completionHandler) == nil {
            completionHandler(.performDefaultHandling, nil)
        }
    }

    func urlSession(
        _ session: URLSession, task: URLSessionTask,
        needNewBodyStream completionHandler: @escaping @Sendable (InputStream?) -> Void
    ) {
        if other?.urlSession?(session, task: task, needNewBodyStream: completionHandler) == nil {
            completionHandler(task.originalRequest?.httpBodyStream)
        }
    }

    func urlSession(
        _ session: URLSession, task: URLSessionTask, didSendBodyData bytesSent: Int64, totalBytesSent: Int64,
        totalBytesExpectedToSend: Int64
    ) {
        other?.urlSession?(
            session, task: task, didSendBodyData: bytesSent, totalBytesSent: totalBytesSent,
            totalBytesExpectedToSend: totalBytesExpectedToSend)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didFinishCollecting metrics: URLSessionTaskMetrics) {
        other?.urlSession?(session, task: task, didFinishCollecting: metrics)
    }
}
