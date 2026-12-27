// Hosts SwiftUI content and backgrounds in UIKit cells.
//
// Used by table and collection views that take a content configuration.
// Uses the hosting controller, edge insets, and layout proposals.
//
// Main parts, in order: configuration, background, and content view.

import UIKit

public struct UIHostingConfiguration<Content: View, Background: View>: UIContentConfiguration {
    fileprivate let content: Content
    fileprivate let backdrop: Background
    fileprivate var insets = EdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16)
    fileprivate var minimumWidth: CGFloat?
    fileprivate var minimumHeight: CGFloat?

    fileprivate init(content: Content, backdrop: Background) {
        self.content = content
        self.backdrop = backdrop
    }

    public func background<B: View>(@ViewBuilder content: () -> B) -> UIHostingConfiguration<Content, B> {
        var configured = UIHostingConfiguration<Content, B>(content: self.content, backdrop: content())
        configured.insets = insets
        configured.minimumWidth = minimumWidth
        configured.minimumHeight = minimumHeight
        return configured
    }

    public func background<S: ShapeStyle>(_ style: S)
        -> UIHostingConfiguration<Content, _UIHostingConfigurationBackgroundView<S>>
    {
        return background { _UIHostingConfigurationBackgroundView(style: style) }
    }

    public func margins(_ edges: Edge.Set = .all, _ length: CGFloat) -> Self {
        return margins(edges, EdgeInsets(top: length, leading: length, bottom: length, trailing: length))
    }

    public func margins(_ edges: Edge.Set = .all, _ insets: EdgeInsets) -> Self {
        var configured = self
        if edges.contains(.top) { configured.insets.top = insets.top }
        if edges.contains(.leading) { configured.insets.leading = insets.leading }
        if edges.contains(.bottom) { configured.insets.bottom = insets.bottom }
        if edges.contains(.trailing) { configured.insets.trailing = insets.trailing }
        return configured
    }

    public func minSize(width: CGFloat? = nil, height: CGFloat? = nil) -> Self {
        var configured = self
        configured.minimumWidth = width
        configured.minimumHeight = height
        return configured
    }

    @MainActor public func makeContentView() -> any UIView & UIContentView {
        return ConfiguredHostingView(self)
    }

    public func updated(for state: any UIConfigurationState) -> Self { return self }
}

extension UIHostingConfiguration where Background == EmptyView {
    public init(@ViewBuilder content: () -> Content) {
        self.init(content: content(), backdrop: EmptyView())
    }
}

nonisolated public struct _UIHostingConfigurationBackgroundView<Style: ShapeStyle>: View {
    let style: Style

    public var body: some View { return Rectangle().fill(style) }
}

private nonisolated struct ConfiguredHostingContent<Content: View, Background: View>: View {
    let configuration: UIHostingConfiguration<Content, Background>

    var body: some View {
        configuration.content
            .padding(configuration.insets)
            .frame(minWidth: configuration.minimumWidth, minHeight: configuration.minimumHeight)
            .background { configuration.backdrop }
    }
}

@MainActor
private final class ConfiguredHostingView<Content: View, Background: View>: UIView, UIContentView {
    private var current: UIHostingConfiguration<Content, Background>
    private let host: UIHostingController<ConfiguredHostingContent<Content, Background>>

    var configuration: any UIContentConfiguration {
        get { return current }
        set {
            guard let configured = newValue as? UIHostingConfiguration<Content, Background> else { return }
            current = configured
            host.rootView = ConfiguredHostingContent(configuration: configured)
            invalidateIntrinsicContentSize()
            setNeedsLayout()
        }
    }

    init(_ configuration: UIHostingConfiguration<Content, Background>) {
        current = configuration
        host = UIHostingController(rootView: ConfiguredHostingContent(configuration: configuration))
        super.init(frame: .zero)
        host.view.backgroundColor = .clear
        addSubview(host.view)
    }

    required init?(coder: NSCoder) { return nil }

    override func layoutSubviews() {
        super.layoutSubviews()
        host.view.frame = bounds
    }

    override func sizeThatFits(_ size: CGSize) -> CGSize {
        return host.measurePresentation(ProposedViewSize(
            width: size.width.isFinite ? size.width : nil,
            height: size.height.isFinite ? size.height : nil))
    }

    override var intrinsicContentSize: CGSize {
        return host.measurePresentation(ProposedViewSize(width: bounds.size.width > 0 ? bounds.size.width : nil,
                                                        height: nil))
    }
}
