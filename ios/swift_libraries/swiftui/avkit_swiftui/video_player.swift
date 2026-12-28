// A video as a SwiftUI view, with the program's own views above the picture.
//
// Used by programs that import both AVKit and SwiftUI. Apple keeps it in a library of its own,
// `_AVKit_SwiftUI`, and so do we. Uses our `SwiftUI` and AVKit's player screen.
//
// Main parts, in order: `VideoPlayer`, the player screen inside it, and the camera button's events.

@_exported import AVKit
import AVFoundation
import Foundation
import SwiftUI
import UIKit

@MainActor @preconcurrency public struct VideoPlayer<VideoOverlay>: View where VideoOverlay: View {
    private let player: AVPlayer?
    private let videoOverlay: VideoOverlay

    @MainActor @preconcurrency public init(player: AVPlayer?, @ViewBuilder videoOverlay: () -> VideoOverlay) {
        (self.player, self.videoOverlay) = (player, videoOverlay())
    }

    @MainActor @preconcurrency public var body: some View {
        PlayerScreen(player: player, overlay: videoOverlay)
    }
}

extension VideoPlayer where VideoOverlay == EmptyView {
    @MainActor @preconcurrency public init(player: AVPlayer?) {
        self.init(player: player) { EmptyView() }
    }
}

extension VideoPlayer: Sendable {}

/// The system's player screen, with the overlay above the picture and below the controls.
private struct PlayerScreen<Overlay: View>: UIViewControllerRepresentable {
    let player: AVPlayer?
    let overlay: Overlay

    @MainActor final class Coordinator {
        var above: UIHostingController<Overlay>?
    }

    func makeCoordinator() -> Coordinator { return Coordinator() }

    func makeUIViewController(context: Context) -> AVPlayerViewController {
        return AVPlayerViewController()
    }

    func updateUIViewController(_ controller: AVPlayerViewController, context: Context) {
        if controller.player !== player { controller.player = player }
        guard Overlay.self != EmptyView.self else { return }
        if let above = context.coordinator.above {
            above.rootView = overlay
            return
        }
        guard let holder = controller.contentOverlayView else { return }
        let above = UIHostingController(rootView: overlay)
        above.view.backgroundColor = .clear
        above.view.frame = holder.bounds
        above.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        holder.addSubview(above.view)
        context.coordinator.above = above
    }

    static func dismantleUIViewController(_ controller: AVPlayerViewController, coordinator: Coordinator) {
        controller.player = nil
    }

    /// All the room there is.
    func sizeThatFits(
        _ proposal: ProposedViewSize, uiViewController: AVPlayerViewController, context: Context
    ) -> CGSize? {
        return proposal.replacingUnspecifiedDimensions(by: CGSize(width: 320, height: 180))
    }
}

// The phone tells games nothing of a camera button, so these actions are never run.
extension View {
    @MainActor @preconcurrency public func onCameraCaptureEvent(
        isEnabled: Bool = true, primaryAction: @escaping (AVCaptureEvent) -> Void,
        secondaryAction: @escaping (AVCaptureEvent) -> Void
    ) -> some View {
        return self
    }

    @MainActor @preconcurrency public func onCameraCaptureEvent(
        isEnabled: Bool = true, action: @escaping (AVCaptureEvent) -> Void
    ) -> some View {
        return self
    }

    @MainActor @preconcurrency public func onCameraCaptureEvent(
        isEnabled: Bool = true, defaultSoundDisabled: Bool = false,
        primaryAction: @escaping (AVCaptureEvent) async -> Void,
        secondaryAction: @escaping (AVCaptureEvent) async -> Void
    ) -> some View {
        return self
    }

    @MainActor @preconcurrency public func onCameraCaptureEvent(
        isEnabled: Bool = true, defaultSoundDisabled: Bool = false, action: @escaping (AVCaptureEvent) async -> Void
    ) -> some View {
        return self
    }

    @MainActor @preconcurrency public func onCameraCaptureEvent(
        isEnabled: Bool = true, defaultSoundDisabled: Bool = false,
        primaryAction: @escaping (AVCaptureEvent) -> Void, secondaryAction: @escaping (AVCaptureEvent) -> Void
    ) -> some View {
        return self
    }

    @MainActor @preconcurrency public func onCameraCaptureEvent(
        isEnabled: Bool = true, defaultSoundDisabled: Bool = false, action: @escaping (AVCaptureEvent) -> Void
    ) -> some View {
        return self
    }
}
