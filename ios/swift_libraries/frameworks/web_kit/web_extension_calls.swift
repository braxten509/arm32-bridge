// Web extensions, tab news, page data buffers and website data proxies.
//
// Used by browser apps.
// Uses the system's web extension classes. No web engine runs here, so no extension can load.
//
// Main parts, in order: loading an extension, tab news, data buffers, and proxies.

import Foundation
import Network
import ObjectiveC

private func extensionRefusal() -> NSError {
    NSError(
        domain: "WKWebExtensionErrorDomain", code: 1,
        userInfo: [NSLocalizedDescriptionKey: "Web extensions can't run on this device."])
}

extension WKWebExtension {
    @MainActor @preconcurrency public convenience init(appExtensionBundle: Bundle) async throws {
        throw extensionRefusal()
    }

    @MainActor @preconcurrency public convenience init(resourceBaseURL: URL) async throws {
        throw extensionRefusal()
    }
}

extension WKWebExtensionController {
    @MainActor @preconcurrency public func didCloseTab(
        _ closedTab: any WKWebExtensionTab, windowIsClosing: Bool = false
    ) {
        __didCloseTab(closedTab, windowIsClosing: windowIsClosing)
    }

    @MainActor @preconcurrency public func didActivateTab(
        _ activatedTab: any WKWebExtensionTab, previousActiveTab previousTab: (any WKWebExtensionTab)? = nil
    ) {
        __didActivateTab(activatedTab, previousActiveTab: previousTab)
    }

    @MainActor @preconcurrency public func didMoveTab(
        _ movedTab: any WKWebExtensionTab, from index: Int, in oldWindow: (any WKWebExtensionWindow)? = nil
    ) {
        __didMoveTab(movedTab, fromIndex: index, inWindow: oldWindow)
    }
}

extension WKWebExtensionContext {
    @MainActor @preconcurrency public func didCloseTab(
        _ closedTab: any WKWebExtensionTab, windowIsClosing: Bool = false
    ) {
        __didCloseTab(closedTab, windowIsClosing: windowIsClosing)
    }

    @MainActor @preconcurrency public func didActivateTab(
        _ activatedTab: any WKWebExtensionTab, previousActiveTab previousTab: (any WKWebExtensionTab)? = nil
    ) {
        __didActivateTab(activatedTab, previousActiveTab: previousTab)
    }

    @MainActor @preconcurrency public func didMoveTab(
        _ movedTab: any WKWebExtensionTab, from index: Int, in oldWindow: (any WKWebExtensionWindow)? = nil
    ) {
        __didMoveTab(movedTab, fromIndex: index, inWindow: oldWindow)
    }
}

@MainActor private var bufferStoreKey: UInt8 = 0
@MainActor private var proxyStoreKey: UInt8 = 0

extension WKUserContentController {
    // Page scripts read these; kept by name and world until a script engine asks for them.
    @MainActor private var buffers: [String: Data] {
        get { objc_getAssociatedObject(self, &bufferStoreKey) as? [String: Data] ?? [:] }
        set { objc_setAssociatedObject(self, &bufferStoreKey, newValue, .OBJC_ASSOCIATION_RETAIN_NONATOMIC) }
    }

    @MainActor private func bufferKey(_ name: String, _ world: WKContentWorld) -> String {
        "\(ObjectIdentifier(world).hashValue) \(name)"
    }

    @MainActor @preconcurrency public func addBuffer(_ buffer: RawSpan, name: String, to contentWorld: WKContentWorld) {
        buffers[bufferKey(name, contentWorld)] = buffer.withUnsafeBytes { Data($0) }
    }

    @MainActor @preconcurrency public func removeBuffer(named name: String, from contentWorld: WKContentWorld) {
        buffers[bufferKey(name, contentWorld)] = nil
    }
}

extension WKWebsiteDataStore {
    @MainActor @preconcurrency public var proxyConfigurations: [ProxyConfiguration] {
        get { objc_getAssociatedObject(self, &proxyStoreKey) as? [ProxyConfiguration] ?? [] }
        set { objc_setAssociatedObject(self, &proxyStoreKey, newValue, .OBJC_ASSOCIATION_RETAIN_NONATOMIC) }
    }
}
