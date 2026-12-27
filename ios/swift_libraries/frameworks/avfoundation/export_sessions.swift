// Exports videos with async calls, reports how far an export is, and adds assets to compositions.
//
// Used by games that save or join recorded videos.
// Uses the export session's completion handler call and its status.
//
// Main parts, in order: exporting, progress states, resuming, and compositions.

@_exported import AVFoundation
import Foundation

extension AVAssetExportSession {
    final public func export(
        to url: URL, as fileType: AVFileType, isolation: isolated (any Actor)? = #isolation
    ) async throws {
        nonisolated(unsafe) let session = self
        outputURL = url
        outputFileType = fileType
        try await withTaskCancellationHandler {
            guard status != .cancelled else { throw CancellationError() }
            await export()
            switch status {
            case .completed:
                break
            case .failed:
                throw self.error ?? NSError(domain: AVFoundationErrorDomain, code: AVError.Code.unknown.rawValue)
            case .cancelled:
                throw CancellationError()
            default:
                fatalError("Unexpected terminal status \(status)")
            }
        } onCancel: {
            session.cancelExport()
        }
    }

    public enum State: Sendable {
        case pending
        case waiting
        case exporting(progress: Progress)
    }

    public func states(
        updateInterval: TimeInterval = .infinity
    ) -> some Sendable & AsyncSequence<AVAssetExportSession.State, Never> {
        nonisolated(unsafe) let session = self
        return AsyncStream<State> { continuation in
            let watcher = Task {
                let progress = Progress(totalUnitCount: 1000)
                var shown = session.status
                // Apple reports each new status, and progress at the asked interval.
                let step = min(max(updateInterval, 0.02), 0.1)
                var waited: TimeInterval = 0
                continuation.yield(shown == .waiting ? .waiting : .pending)
                while !Task.isCancelled {
                    let current = session.status
                    if current == .completed || current == .failed || current == .cancelled { break }
                    let due = waited >= updateInterval
                    if current != shown || (due && current == .exporting) {
                        shown = current
                        waited = 0
                        progress.completedUnitCount = Int64(session.progress * 1000)
                        if current == .exporting {
                            continuation.yield(.exporting(progress: progress))
                        } else if current == .waiting {
                            continuation.yield(.waiting)
                        }
                    }
                    try? await Task.sleep(nanoseconds: UInt64(step * 1_000_000_000))
                    waited += step
                }
                continuation.finish()
            }
            continuation.onTermination = { _ in watcher.cancel() }
        }
    }

    public enum ResumptionState: Sendable {
        case resumable(isResumingFromPreviousState: Bool)
        case notResumable(failureReason: AVAssetExportSession.ResumptionFailureReason)
    }

    public func configureForResumableExport() async -> AVAssetExportSession.ResumptionState {
        // Exports here always start from the beginning.
        .notResumable(failureReason: .unsupportedForPresetOnPlatform)
    }
}

extension AVMutableComposition {
    final public func insertTimeRange(
        _ timeRange: CMTimeRange, of asset: AVAsset, at time: CMTime,
        isolation: isolated (any Actor)? = #isolation
    ) async throws {
        let tracks = try await asset.load(.tracks)
        for track in tracks {
            _ = try await track.load(.formatDescriptions)
        }
        try {
            try insertTimeRange(timeRange, of: asset, at: time)
        }()
    }
}
