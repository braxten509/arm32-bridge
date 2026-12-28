// Puts a page's web view on the screen and does to it what the view's modifiers ask.
//
// Used by `web_view.swift`.
// Uses the settings of `web_modifiers.swift` and the web view's scroll view.
//
// Main parts, in order: the representable, then the host: settings, scrolling, and watching.

@_spi(Kits) import SwiftUI
import UIKit
@_spi(Kits) import WebKit

struct WebScreen: UIViewRepresentable {
    let page: WebPage
    @Environment(\.webSettings) private var settings

    func makeUIView(context: Context) -> WebHost { return WebHost() }

    func updateUIView(_ host: WebHost, context: Context) {
        host.show(page.kitWebView, settings)
    }

    /// All the room there is.
    func sizeThatFits(_ proposal: ProposedViewSize, uiView: WebHost, context: Context) -> CGSize? {
        return proposal.replacingUnspecifiedDimensions(by: CGSize(width: 320, height: 240))
    }
}

@MainActor final class WebHost: UIView {
    private var web: WKWebView?
    private var settings = WebSettings()
    private var link: CADisplayLink?
    /// What each watcher saw last.
    private var seen: [AnyHashable] = []
    private var applied: ScrollPosition?
    private var appliedSize = CGSize.zero
    private var hasClearBackground = false

    func show(_ view: WKWebView, _ settings: WebSettings) {
        if web !== view {
            web?.removeFromSuperview()
            view.frame = bounds
            view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            addSubview(view)
            web = view
            applied = nil
        }
        self.settings = settings
        apply(to: view)
        follow(view.scrollView)
        watch()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        web?.frame = bounds
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        watch()
    }

    /// What a modifier named is set; what it left automatic stays as the web view has it.
    private func apply(to web: WKWebView) {
        if let allowed = settings.backForward { web.allowsBackForwardNavigationGestures = allowed }
        if let allowed = settings.linkPreviews { web.allowsLinkPreview = allowed }
        if let allowed = settings.magnification { web.scrollView.pinchGestureRecognizer?.isEnabled = allowed }
        if let allowed = settings.textSelection { web.configuration.preferences.isTextInteractionEnabled = allowed }
        if let allowed = settings.elementFullscreen {
            web.configuration.preferences.isElementFullscreenEnabled = allowed
        }
        if settings.hidesBackground != hasClearBackground {
            hasClearBackground = settings.hidesBackground
            web.isOpaque = !hasClearBackground
            web.backgroundColor = hasClearBackground ? .clear : .white
            web.scrollView.backgroundColor = web.backgroundColor
        }
    }

    // MARK: Scrolling

    /// Goes where the program's position says, unless a finger put it where it is.
    private func follow(_ scroll: UIScrollView) {
        guard let wanted = settings.position?.wrappedValue, !wanted.isPositionedByUser else { return }
        // A page that has only now grown is scrolled again, so that its far end is reached.
        guard wanted != applied || scroll.contentSize != appliedSize else { return }
        (applied, appliedSize) = (wanted, scroll.contentSize)
        let inset = scroll.adjustedContentInset
        let right = max(-inset.left, scroll.contentSize.width + inset.right - scroll.bounds.width)
        let bottom = max(-inset.top, scroll.contentSize.height + inset.bottom - scroll.bounds.height)
        var offset = scroll.contentOffset
        if let edge = wanted.edge {
            switch edge {
            case .top: offset.y = -inset.top
            case .bottom: offset.y = bottom
            case .leading: offset.x = -inset.left
            case .trailing: offset.x = right
            }
        }
        if let x = wanted.x { offset.x = x }
        if let y = wanted.y { offset.y = y }
        scroll.setContentOffset(offset, animated: false)
    }

    // MARK: Watching

    /// Looks at the scroll view with each picture, only while something asks about it.
    private func watch() {
        let isAsked = window != nil && (!settings.watches.isEmpty || settings.position != nil)
        if isAsked && link == nil {
            let made = CADisplayLink(target: self, selector: #selector(look))
            made.add(to: .main, forMode: .common)
            link = made
        } else if !isAsked {
            link?.invalidate()
            link = nil
        }
    }

    @objc private func look() {
        guard let scroll = web?.scrollView else { return }
        if let binding = settings.position, scroll.isDragging || scroll.isDecelerating {
            var moved = binding.wrappedValue
            if !moved.isPositionedByUser {
                moved.kitNoteMoved()
                binding.wrappedValue = moved
            }
        } else {
            follow(scroll)
        }
        let inset = scroll.adjustedContentInset
        let geometry = ScrollGeometry(
            contentOffset: scroll.contentOffset, contentSize: scroll.contentSize,
            contentInsets: EdgeInsets(top: inset.top, leading: inset.left, bottom: inset.bottom, trailing: inset.right),
            containerSize: CGSize(
                width: max(0, scroll.bounds.width - inset.left - inset.right),
                height: max(0, scroll.bounds.height - inset.top - inset.bottom)))
        for (index, watch) in settings.watches.enumerated() {
            let now = watch.value(geometry)
            if index >= seen.count {
                seen.append(now)
                watch.tell(now, now)
            } else if seen[index] != now {
                let last = seen[index]
                seen[index] = now
                watch.tell(last, now)
            }
        }
    }
}
