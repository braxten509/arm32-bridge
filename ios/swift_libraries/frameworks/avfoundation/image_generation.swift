// Makes still pictures from a video with async calls, one at a time or as a stream.
//
// Used by games that show thumbnails of videos.
// Uses the image generator's completion handler calls.
//
// Main parts, in order: one picture, the stream of pictures, and its results.

@_exported import AVFoundation
import Foundation

private struct Picture: @unchecked Sendable {
    let image: CGImage
    let actualTime: CMTime
}

private func pictureError(_ error: (any Error)?) -> any Error {
    error ?? NSError(domain: AVFoundationErrorDomain, code: AVError.Code.unknown.rawValue)
}

extension AVAssetImageGenerator {
    public func image(at time: CMTime) async throws -> (image: CGImage, actualTime: CMTime) {
        let picture = try await withCheckedThrowingContinuation {
            (continuation: CheckedContinuation<Picture, any Error>) in
            generateCGImagesAsynchronously(forTimes: [NSValue(time: time)]) {
                _, image, actualTime, _, error in
                if let image {
                    continuation.resume(returning: Picture(image: image, actualTime: actualTime))
                } else {
                    continuation.resume(throwing: pictureError(error))
                }
            }
        }
        return (picture.image, picture.actualTime)
    }

    public func images(for times: [CMTime]) -> sending AVAssetImageGenerator.Images {
        let (stream, continuation) = AsyncStream<AVAssetImageGenerator.Images.Element>.makeStream()
        if times.isEmpty {
            continuation.finish()
        } else {
            let remaining = Countdown(times.count)
            let requests = times.map { NSValue(time: $0) }
            generateCGImagesAsynchronously(forTimes: requests) { requestedTime, image, actualTime, _, error in
                if let image {
                    continuation.yield(
                        .success(requestedTime: requestedTime, image: image, actualTime: actualTime))
                } else {
                    continuation.yield(.failure(requestedTime: requestedTime, error: pictureError(error)))
                }
                if remaining.countOne() { continuation.finish() }
            }
        }
        return Images(stream.makeAsyncIterator())
    }

    public struct Images: AsyncSequence, AsyncIteratorProtocol {
        @frozen public enum Element: Sendable {
            case success(requestedTime: CMTime, image: CGImage, actualTime: CMTime)
            case failure(requestedTime: CMTime, error: any Error)
        }

        private var base: AsyncStream<Element>.Iterator

        fileprivate init(_ base: AsyncStream<Element>.Iterator) { self.base = base }

        public func makeAsyncIterator() -> AVAssetImageGenerator.Images { self }

        public mutating func next() async -> AVAssetImageGenerator.Images.Element? {
            await base.next()
        }

        public typealias AsyncIterator = AVAssetImageGenerator.Images
        public typealias Failure = Never
    }
}

/// Counts the answers still due, from whichever thread they arrive on.
private final class Countdown: @unchecked Sendable {
    private let lock = NSLock()
    private var left: Int

    init(_ left: Int) { self.left = left }

    /// Counts one answer and tells whether it was the last.
    func countOne() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        left -= 1
        return left == 0
    }
}

extension AVAssetImageGenerator.Images.Element {
    public var requestedTime: CMTime {
        switch self {
        case .success(let requestedTime, _, _), .failure(let requestedTime, _):
            return requestedTime
        }
    }

    public var image: CGImage {
        get throws {
            switch self {
            case .success(_, let image, _): return image
            case .failure(_, let error): throw error
            }
        }
    }

    public var actualTime: CMTime {
        get throws {
            switch self {
            case .success(_, _, let actualTime): return actualTime
            case .failure(_, let error): throw error
            }
        }
    }
}
