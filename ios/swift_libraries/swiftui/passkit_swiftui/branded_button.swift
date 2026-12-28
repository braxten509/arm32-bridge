// One UIKit wallet button in SwiftUI, with what a tap does.
//
// Used by the three button views of this folder.
// Uses the buttons of our PassKit, which draw their own words and colors.
//
// Main parts, in order: the view.

import SwiftUI
import UIKit

struct BrandedButton: UIViewRepresentable {
    /// Makes the button; a button keeps the looks it was made with, so give another look another identity.
    let make: @MainActor () -> UIControl
    let tap: () -> Void

    @MainActor final class Coordinator: NSObject {
        var tap: (() -> Void)?

        @objc func tapped() { tap?() }
    }

    func makeCoordinator() -> Coordinator { return Coordinator() }

    func makeUIView(context: Context) -> UIControl {
        let button = make()
        button.addTarget(context.coordinator, action: #selector(Coordinator.tapped), for: .touchUpInside)
        return button
    }

    func updateUIView(_ button: UIControl, context: Context) {
        context.coordinator.tap = tap
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UIControl, context: Context) -> CGSize? {
        return proposal.replacingUnspecifiedDimensions(by: CGSize(width: 200, height: 44))
    }
}
