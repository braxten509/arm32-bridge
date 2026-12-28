// What the UIKit tip views share: the look an app set and the SwiftUI card hosted inside them.
//
// Used by `TipUIView`, the collection cells and the popover controller.
// Uses the tip card and `UIHostingController`.
//
// Main parts, in order: the hosted view, then the host that sizes and places it.

import Foundation
import SwiftUI
import UIKit

private struct HostedTip: View {
    let tip: (any Tip)?
    let arrowEdge: Edge?
    let inPopover: Bool
    let look: TipLook
    let action: @MainActor @Sendable (Tips.Action) -> Void
    @ObservedObject private var store = TipStore.shared

    var body: some View {
        if let tip, tip.status == .available {
            TipCard(tip: tip, arrowEdge: arrowEdge, anchorID: nil, inPopover: inPopover, action: action)
                .environment(\.tipLook, look)
                .onAppear { TipStore.shared.appeared(tip.id) }
                .onDisappear { TipStore.shared.disappeared(tip.id) }
        }
    }
}

@MainActor final class TipHost {
    var tip: (any Tip)?
    var arrowEdge: Edge?
    var inPopover = false
    var look = TipLook()
    var action: @MainActor @Sendable (Tips.Action) -> Void = { _ in }
    /// Told when the tip's size may have changed.
    var resized: (() -> Void)?

    private let controller = UIHostingController(rootView: AnyView(EmptyView()))
    private var watching: UUID?

    var view: UIView {
        controller.view
    }

    func attach(to parent: UIView) {
        controller.view.backgroundColor = .clear
        parent.addSubview(controller.view)
        if watching == nil {
            watching = TipStore.shared.watch { [weak self] in
                DispatchQueue.main.async {
                    MainActor.assumeIsolated { self?.refresh() }
                }
            }
        }
        refresh()
    }

    func refresh() {
        controller.rootView = AnyView(
            HostedTip(tip: tip, arrowEdge: arrowEdge, inPopover: inPopover, look: look, action: action))
        resized?()
    }

    func size(fitting width: CGFloat) -> CGSize {
        guard let tip, tip.status == .available else { return .zero }
        let wide = width > 0 ? width : 320
        let fitted = controller.sizeThatFits(in: CGSize(width: wide, height: 10_000))
        return CGSize(width: wide, height: ceil(fitted.height))
    }

    func release() {
        if let watching {
            TipStore.shared.unwatch(watching)
            self.watching = nil
        }
    }
}
