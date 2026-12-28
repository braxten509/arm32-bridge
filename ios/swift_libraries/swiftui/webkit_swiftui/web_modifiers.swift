// The modifiers of a `WebView`, and what a `WebPage` tells in SwiftUI's own types.
//
// Used by programs; the screen of `web_screen.swift` reads the settings made here.
// Uses the environment to carry them to the web views below.
//
// Main parts, in order: the settings, the view's modifiers, the page's color and an action's keys.

import Foundation
@_spi(Kits) import SwiftUI
import UIKit
@_spi(Kits) import WebKit

/// One thing a program wants to hear about a page's scrolling.
struct WebScrollWatch {
    let value: (ScrollGeometry) -> AnyHashable
    let tell: (AnyHashable, AnyHashable) -> Void
}

struct WebSettings {
    var backForward: Bool?
    var magnification: Bool?
    var linkPreviews: Bool?
    var textSelection: Bool?
    var elementFullscreen: Bool?
    var hidesBackground = false
    var position: Binding<ScrollPosition>?
    var watches: [WebScrollWatch] = []
}

private struct WebSettingsKey: EnvironmentKey {
    static var defaultValue: WebSettings { return WebSettings() }
}

extension EnvironmentValues {
    var webSettings: WebSettings {
        get { return self[WebSettingsKey.self] }
        set { self[WebSettingsKey.self] = newValue }
    }
}

extension View {
    nonisolated public func webViewBackForwardNavigationGestures(
        _ value: WebView.BackForwardNavigationGesturesBehavior
    ) -> some View {
        return transformEnvironment(\.webSettings) { $0.backForward = value.allowed }
    }

    nonisolated public func webViewMagnificationGestures(
        _ value: WebView.MagnificationGesturesBehavior
    ) -> some View {
        return transformEnvironment(\.webSettings) { $0.magnification = value.allowed }
    }

    nonisolated public func webViewLinkPreviews(_ value: WebView.LinkPreviewBehavior) -> some View {
        return transformEnvironment(\.webSettings) { $0.linkPreviews = value.allowed }
    }

    nonisolated public func webViewTextSelection<S>(_ selectability: S) -> some View where S: TextSelectability {
        return transformEnvironment(\.webSettings) { $0.textSelection = S.allowsSelection }
    }

    nonisolated public func webViewElementFullscreenBehavior(
        _ value: WebView.ElementFullscreenBehavior
    ) -> some View {
        return transformEnvironment(\.webSettings) { $0.elementFullscreen = value.allowed }
    }

    nonisolated public func webViewContentBackground(_ visibility: Visibility) -> some View {
        return transformEnvironment(\.webSettings) { $0.hidesBackground = visibility == .hidden }
    }

    nonisolated public func webViewOnScrollGeometryChange<T>(
        for type: T.Type, of transform: @escaping (ScrollGeometry) -> T, action: @escaping (T, T) -> Void
    ) -> some View where T: Hashable {
        let watch = WebScrollWatch(
            value: { AnyHashable(transform($0)) },
            tell: { old, new in
                if let old = old.base as? T, let new = new.base as? T { action(old, new) }
            })
        return transformEnvironment(\.webSettings) { $0.watches.append(watch) }
    }

    nonisolated public func webViewScrollPosition(_ position: Binding<ScrollPosition>) -> some View {
        return transformEnvironment(\.webSettings) { $0.position = position }
    }

    /// The other ways to scroll that SwiftUI knows are not on a phone, so there is nothing to turn on or off.
    nonisolated public func webViewScrollInputBehavior(
        _ behavior: ScrollInputBehavior, for input: ScrollInputKind
    ) -> some View {
        return self
    }
}

extension WebPage {
    @MainActor final public var themeColor: Color? {
        // Reading the address notes that the caller wants to hear of the next page, which may have another color.
        _ = url
        return kitWebView.themeColor.map { color in Color(uiColor: color) }
    }
}

extension WebPage.NavigationAction {
    @MainActor public var modifierFlags: EventModifiers {
        let flags = kitAction.modifierFlags
        var keys: EventModifiers = []
        if flags.contains(.alphaShift) { keys.insert(.capsLock) }
        if flags.contains(.shift) { keys.insert(.shift) }
        if flags.contains(.control) { keys.insert(.control) }
        if flags.contains(.alternate) { keys.insert(.option) }
        if flags.contains(.command) { keys.insert(.command) }
        if flags.contains(.numericPad) { keys.insert(.numericPad) }
        return keys
    }
}
