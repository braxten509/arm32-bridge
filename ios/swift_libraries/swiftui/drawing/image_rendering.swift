// Lays out a view away from the screen and draws it into an image or context.
//
// Used by programs that export SwiftUI views.
// Uses the normal view tree and UIKit's image rendering surface.
//
// Main parts, in order: renderer settings, image creation, and layout.

import Combine
import CoreGraphics
import UIKit

public final class ImageRenderer<Content: View>: ObservableObject {
    public let objectWillChange = PassthroughSubject<Void, Never>()
    @usableFromInline var observationEnabled = true

    @MainActor public var content: Content { didSet { changed() } }
    @MainActor public var proposedSize = ProposedViewSize.unspecified { didSet { changed() } }
    @MainActor public var scale: CGFloat = 1 { didSet { changed() } }
    @MainActor public var isOpaque = false { didSet { changed() } }
    @MainActor public var colorMode = ColorRenderingMode.nonLinear { didSet { changed() } }

    @MainActor public var allowedDynamicRange: Image.DynamicRange? { didSet { changed() } }

    @MainActor public init(content view: Content) { content = view }

    @MainActor public var uiImage: UIImage? {
        guard scale.isFinite, scale > 0 else { return nil }
        var result: UIImage?
        render(rasterizationScale: scale) { size, draw in
            let format = UIGraphicsImageRendererFormat()
            format.scale = scale
            format.opaque = isOpaque
            let highRange = allowedDynamicRange.map { $0 != .standard } ?? (colorMode == .extendedLinear)
            format.preferredRange = highRange ? .extended : .standard
            result = UIGraphicsImageRenderer(size: size, format: format).image { context in
                let graphics = context.cgContext
                graphics.saveGState()
                graphics.translateBy(x: 0, y: size.height)
                graphics.scaleBy(x: 1, y: -1)
                draw(graphics)
                graphics.restoreGState()
            }
        }
        return result
    }

    @MainActor public var cgImage: CGImage? { return uiImage?.cgImage }

    @MainActor public func render(
        rasterizationScale: CGFloat = 1, renderer: (CGSize, (CGContext) -> Void) -> Void
    ) {
        let host = HostingView(frame: .zero)
        let node = Node(updates: host.updates, parent: nil, kind: Content.self)
        defer { node.end() }
        var settings = EnvironmentValues()
        settings.displayScale = rasterizationScale
        let output = make(content, 0, _ViewInputs(node: node, environment: settings))
        let size = layered(output.items(), .center).size(proposedSize)
        guard size.width.isFinite, size.height.isFinite, size.width > 0, size.height > 0 else { return }

        host.bounds = CGRect(origin: .zero, size: size)
        host.direction = settings.layoutDirection
        host.items = output.items
        host.setNeedsLayout()
        host.layoutIfNeeded()
        // Views that measure themselves ask for another layout, which on a screen the next turns give.
        for _ in 0..<4 { host.updates.carryOut() }
        host.layoutIfNeeded()
        sharpen(host, to: rasterizationScale)
        renderer(size) { context in
            context.saveGState()
            defer { context.restoreGState() }
            context.translateBy(x: 0, y: size.height)
            context.scaleBy(x: 1, y: -1)
            host.layer.render(in: context)
        }
    }

    /// Views that draw themselves, such as text, start at the screen's scale: raises them to a finer one.
    @MainActor private func sharpen(_ view: UIView, to scale: CGFloat) {
        if view.contentScaleFactor == UIScreen.main.scale && view.contentScaleFactor < scale {
            view.contentScaleFactor = scale
            view.setNeedsDisplay()
        }
        for child in view.subviews { sharpen(child, to: scale) }
    }

    private func changed() {
        if observationEnabled { objectWillChange.send(()) }
    }
}
