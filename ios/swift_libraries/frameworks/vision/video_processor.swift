// Runs requests over a video's pictures and streams what each finds.
//
// Used by programs that analyse a recorded video.
// Uses AVFoundation's reader and our request types.
//
// Main parts, in order: one run's state, how often, adding and removing requests, the reading.

import AVFoundation
import CoreImage
import CoreMedia
import CoreVideo
import Foundation

private struct VideoJob {
    let name: UUID
    let request: any VisionRequest
    let cadence: VideoProcessor.Cadence?
    let give: (Result<Any, Error>) -> Void
    let close: () -> Void
}

// One analysis from start to end: its own requests, and whether it was called off.
private final class VideoRun: @unchecked Sendable {
    private let lock = NSLock()
    private var jobs: [VideoJob]
    private var isOver = false
    private var wasCanceled = false

    init(_ jobs: [VideoJob]) {
        self.jobs = jobs
    }

    var isCanceled: Bool {
        lock.lock()
        defer { lock.unlock() }
        return wasCanceled
    }

    // Takes a request while the run is under way; `false` once it has ended.
    func add(_ job: VideoJob) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard !isOver else { return false }
        jobs.append(job)
        return true
    }

    func current() -> [VideoJob] {
        lock.lock()
        defer { lock.unlock() }
        return jobs
    }

    func take(_ matches: (VideoJob) -> Bool) -> [VideoJob] {
        lock.lock()
        defer { lock.unlock() }
        let found = jobs.filter(matches)
        jobs.removeAll(where: matches)
        return found
    }

    // Ends the run and hands back the requests still open.
    func end(canceled: Bool = false) -> [VideoJob] {
        lock.lock()
        defer { lock.unlock() }
        let left = jobs
        (jobs, isOver, wasCanceled) = ([], true, wasCanceled || canceled)
        return left
    }
}

public final class VideoProcessor: @unchecked Sendable {
    public enum Cadence: Sendable, Equatable, Hashable {
        case timeInterval(_: CMTime)
        case frameInterval(_: Int)

        public static func == (a: VideoProcessor.Cadence, b: VideoProcessor.Cadence) -> Bool {
            switch (a, b) {
            case (.timeInterval(let x), .timeInterval(let y)): return CMTimeCompare(x, y) == 0
            case (.frameInterval(let x), .frameInterval(let y)): return x == y
            default: return false
            }
        }

        public func hash(into hasher: inout Hasher) {
            switch self {
            case .timeInterval(let time): hasher.combine(time.seconds)
            case .frameInterval(let frames): hasher.combine(frames)
            }
        }

        public var hashValue: Int {
            var hasher = Hasher()
            hash(into: &hasher)
            return hasher.finalize()
        }
    }

    private let url: URL
    private let lock = NSLock()
    // Requests added while nothing runs, for the next run.
    private var waiting: [VideoJob] = []
    // Runs started and not yet ended, oldest first.
    private var runs: [VideoRun] = []
    private let queue = DispatchQueue(label: "VideoProcessor")

    public init(_ videoURL: URL) {
        url = videoURL
    }

    deinit {
        for job in waiting + runs.flatMap({ $0.end(canceled: true) }) { job.close() }
    }

    public final func addRequest<T>(
        _ request: T, cadence: VideoProcessor.Cadence? = nil
    ) async throws -> some AsyncSequence<T.Result, any Error> where T: VisionRequest {
        guard request is any VisionWork else {
            throw VisionError.unsupportedRequest("\(T.self) cannot be performed")
        }
        return AsyncThrowingStream<T.Result, Error> { continuation in
            add(VideoJob(
                name: UUID(), request: request, cadence: cadence,
                give: { result in
                    switch result {
                    case .success(let value):
                        if let typed = value as? T.Result { continuation.yield(typed) }
                    case .failure(let error): continuation.finish(throwing: error)
                    }
                },
                close: { continuation.finish() }))
        }
    }

    private func add(_ job: VideoJob) {
        lock.lock()
        defer { lock.unlock() }
        if runs.last?.add(job) != true { waiting.append(job) }
    }

    private func taken(_ matches: (VideoJob) -> Bool) -> [VideoJob] {
        lock.lock()
        defer { lock.unlock() }
        var found = waiting.filter(matches)
        waiting.removeAll(where: matches)
        for run in runs { found += run.take(matches) }
        return found
    }

    public final func removeRequest(_ request: any VisionRequest) async -> Bool {
        let wanted = request.descriptor
        let found = taken { $0.request.descriptor == wanted }
        for job in found { job.close() }
        return !found.isEmpty
    }

    public final func cancel() async {
        for job in stop() { job.close() }
    }

    // Calls off every run and hands back every open request.
    private func stop() -> [VideoJob] {
        lock.lock()
        defer { lock.unlock() }
        let left = waiting + runs.flatMap { $0.end(canceled: true) }
        (waiting, runs) = ([], [])
        return left
    }

    public final func startAnalysis(of timeRange: CMTimeRange? = nil) {
        lock.lock()
        let run = VideoRun(waiting)
        waiting = []
        runs.append(run)
        lock.unlock()
        queue.async { [weak self] in self?.read(run, timeRange) }
    }

    // Ends `run`, telling its open requests of `error` if the film could not be read to the end.
    private func finish(_ run: VideoRun, _ error: (any Error)?) {
        lock.lock()
        runs.removeAll { $0 === run }
        lock.unlock()
        for job in run.end() {
            if let error { job.give(.failure(error)) } else { job.close() }
        }
    }

    private func read(_ run: VideoRun, _ timeRange: CMTimeRange?) {
        guard !run.isCanceled else { return }
        let unreadable = VisionError.ioError("the video cannot be read")
        let asset = AVURLAsset(url: url)
        let settings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA]
        guard let track = asset.tracks(withMediaType: .video).first else {
            finish(run, unreadable)
            return
        }
        let made: AVAssetReader
        do {
            made = try AVAssetReader(asset: asset)
        } catch {
            finish(run, error)
            return
        }
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: settings)
        made.add(output)
        if let range = timeRange { made.timeRange = range }
        guard made.startReading() else {
            finish(run, made.error ?? unreadable)
            return
        }
        var frame = 0
        var last: [UUID: CMTime] = [:]
        while !run.isCanceled, made.status == .reading, let sample = output.copyNextSampleBuffer() {
            let time = CMSampleBufferGetPresentationTimeStamp(sample)
            guard let pixels = CMSampleBufferGetImageBuffer(sample) else { continue }
            let source = VisionSource(picture: CIImage(cvPixelBuffer: pixels), orientation: .up)
            for job in run.current() where due(job, frame: frame, time: time, last: last[job.name]) {
                last[job.name] = time
                guard let work = job.request as? any VisionWork else { continue }
                do {
                    job.give(.success(try work.answer(source)))
                } catch {
                    job.give(.failure(error))
                    _ = run.take { $0.name == job.name }
                }
            }
            frame += 1
        }
        // Only the reading thread stops its reader.
        if run.isCanceled { made.cancelReading() }
        finish(run, made.status == .failed ? made.error ?? unreadable : nil)
    }

    private func due(_ job: VideoJob, frame: Int, time: CMTime, last: CMTime?) -> Bool {
        switch job.cadence {
        case .frameInterval(let every):
            return frame % max(every, 1) == 0
        case .timeInterval(let gap):
            guard let before = last else { return true }
            return CMTimeCompare(CMTimeSubtract(time, before), gap) >= 0
        case nil:
            return true
        }
    }
}
