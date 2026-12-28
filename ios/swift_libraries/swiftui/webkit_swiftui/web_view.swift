// A web page on the screen: `WebView` over our web view, showing a `WebPage` or an address.
//
// Used by programs that import WebKit beside SwiftUI.
// Uses `WebPage` of the WebKit layer and the screen of `web_screen.swift`.
//
// Main parts, in order: the view, its choices, and the page it keeps for an address.

import Foundation
@_spi(Kits) import SwiftUI
@_exported import WebKit

@MainActor @preconcurrency public struct WebView: View {
    private let page: WebPage?
    private let address: URL?

    @MainActor @preconcurrency public init(_ page: WebPage) {
        (self.page, address) = (page, nil)
    }

    @MainActor @preconcurrency public init(url: URL?) {
        (page, address) = (nil, url)
    }

    @MainActor @preconcurrency public var body: some View {
        if let page {
            WebScreen(page: page)
        } else {
            AddressScreen(address: address)
        }
    }
}

extension WebView: Sendable {}

extension WebView {
    /// Whether a swipe from an edge goes back and forward.
    public struct BackForwardNavigationGesturesBehavior: Sendable {
        let allowed: Bool?

        public static let automatic = BackForwardNavigationGesturesBehavior(allowed: nil)
        public static let enabled = BackForwardNavigationGesturesBehavior(allowed: true)
        public static let disabled = BackForwardNavigationGesturesBehavior(allowed: false)
    }

    /// Whether two fingers make the page larger.
    public struct MagnificationGesturesBehavior: Sendable {
        let allowed: Bool?

        public static let automatic = MagnificationGesturesBehavior(allowed: nil)
        public static let enabled = MagnificationGesturesBehavior(allowed: true)
        public static let disabled = MagnificationGesturesBehavior(allowed: false)
    }

    /// Whether a held link shows what it leads to.
    public struct LinkPreviewBehavior: Sendable {
        let allowed: Bool?

        public static let automatic = LinkPreviewBehavior(allowed: nil)
        public static let enabled = LinkPreviewBehavior(allowed: true)
        public static let disabled = LinkPreviewBehavior(allowed: false)
    }

    /// Whether a part of the page may take the whole screen.
    public struct ElementFullscreenBehavior: Sendable {
        let allowed: Bool?

        public static let automatic = ElementFullscreenBehavior(allowed: nil)
        public static let enabled = ElementFullscreenBehavior(allowed: true)
        public static let disabled = ElementFullscreenBehavior(allowed: false)
    }

    /// What a held finger is on.
    public struct ActivatedElementInfo: Hashable, Sendable {
        public let linkURL: URL?
    }
}

/// Keeps the page of a view made from an address, and loads the address when it changes.
@MainActor private final class AddressPage {
    private(set) lazy var page = WebPage()
    private var loaded: URL?

    func show(_ address: URL?) {
        guard address != loaded else { return }
        loaded = address
        _ = page.load(address)
    }
}

private struct AddressScreen: View {
    let address: URL?
    @State private var held = AddressPage()

    var body: some View {
        WebScreen(page: held.page)
            .onAppear { held.show(address) }
            .onChange(of: address) { _, next in held.show(next) }
    }
}
