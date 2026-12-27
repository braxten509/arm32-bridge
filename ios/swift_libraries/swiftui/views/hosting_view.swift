// Lets UIKit embed a SwiftUI root and measure its content.
//
// Used by drag previews and programs that construct a hosting view directly.
// Uses the shared hosting controller and the layout engine.
//
// Main parts, in order: sizing choices, renderer settings, debug data, and hosting view.

import UIKit

public struct UIHostingControllerSizingOptions: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let preferredContentSize = Self(rawValue: 1 << 0)
    public static let intrinsicContentSize = Self(rawValue: 1 << 1)
}

public struct _RendererConfiguration {
    public enum Renderer {
        case `default`
        indirect case rasterized(_ options: RasterizationOptions = .init())
    }

    public struct RasterizationOptions {
        public var colorMode: ColorRenderingMode = .nonLinear
        public var rbColorMode: Int32?
        public var rendersAsynchronously = false
        public var isOpaque = false
        public var drawsPlatformViews = true
        public var prefersDisplayCompositing = false
        public var maxDrawableCount = 3

        public init() {}
    }

    public var renderer: Renderer
    public var minFrameInterval: Double = 0

    public init(renderer: Renderer = .default) { self.renderer = renderer }
    public static func rasterized(_ options: RasterizationOptions = .init()) -> Self {
        return Self(renderer: .rasterized(options))
    }
}

public enum _ViewDebug {
    public struct Data {
        let type: Any.Type
        let children: [Data]

        init(_ node: Node) {
            type = (node.value as? AnyKept).map { Swift.type(of: $0.anyValue) } ?? Never.self
            children = node.childrenInOrder.map { Data($0) }
        }
    }
}

@MainActor @preconcurrency
open class _UIHostingView<Content: View>: UIView {
    private var host: UIHostingController<Content>?
    public final var _rendererConfiguration = _RendererConfiguration()

    public final var _rendererObject: AnyObject? { return host?.view?.layer }

    public var rootView: Content {
        get {
            guard let host else { fatalError("A root view must be set before it can be read") }
            return host.rootView
        }
        set {
            if let host { host.rootView = newValue } else { connect(newValue) }
            invalidateIntrinsicContentSize()
            setNeedsLayout()
        }
    }

    public required init(rootView: Content) {
        super.init(frame: .zero)
        connect(rootView)
    }

    public override init(frame: CGRect) { super.init(frame: frame) }
    public required init?(coder: NSCoder) { super.init(coder: coder) }

    private func connect(_ content: Content) {
        let controller = UIHostingController(rootView: content)
        host = controller
        controller.view.backgroundColor = .clear
        controller.view.frame = bounds
        addSubview(controller.view)
    }

    open override func layoutSubviews() {
        super.layoutSubviews()
        host?.view.frame = bounds
    }

    open override func sizeThatFits(_ size: CGSize) -> CGSize {
        return host?.sizeThatFits(in: size) ?? .zero
    }

    public final func _viewDebugData() -> [_ViewDebug.Data] { return host?.viewDebugData() ?? [] }

    public final func _renderForTest(interval: Double) {
        layoutIfNeeded()
        host?._render(seconds: interval)
    }

    public final func _renderAsyncForTest(interval: Double) -> Bool {
        _renderForTest(interval: interval)
        return false
    }
}

@MainActor
public protocol _UIHostingViewable: AnyObject {
    var rootView: AnyView { get set }
    func _render(seconds: Double)
    func _forEachIdentifiedView(body: (_IdentifiedViewProxy) -> Void)
    func sizeThatFits(in size: CGSize) -> CGSize
    var _disableSafeArea: Bool { get set }
    var _rendererConfiguration: _RendererConfiguration { get set }
    var _rendererObject: AnyObject? { get }
}

extension _UIHostingView: _UIHostingViewable where Content == AnyView {}

extension _UIHostingView {
    public func _render(seconds: Double) { _renderForTest(interval: seconds) }

    public func sizeThatFits(in size: CGSize) -> CGSize { return sizeThatFits(size) }

    public var _disableSafeArea: Bool {
        get { return host?._disableSafeArea ?? false }
        set { host?._disableSafeArea = newValue }
    }

    public func _forEachIdentifiedView(body: (_IdentifiedViewProxy) -> Void) {
        host?.walkIdentifiedViews(body)
    }
}
