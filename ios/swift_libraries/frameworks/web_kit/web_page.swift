// A web page without a view of its own: loading, observing and talking to it from Swift.
//
// Used by games that drive a page from SwiftUI or plain code.
// Uses a web view it keeps, the bridges and navigation streams of this folder.
//
// Main parts, in order: making a page, its observed properties, loading, scripts and media.

import Foundation
import Observation
import Security

@MainActor public final class WebPage {
    let webView: WKWebView
    let streams = NavigationStreams()
    private var bridge: WebPageBridge?
    private nonisolated let registrar = ObservationRegistrar()

    /// The view that loads for this page, for the kit that puts it on the screen.
    @_spi(Kits) public var kitWebView: WKWebView { webView }

    private init(
        configuration: WebPage.Configuration, decider: (any WebPage.NavigationDeciding)?,
        presenter: (any WebPage.DialogPresenting)?
    ) {
        let viewConfiguration = configuration.makeViewConfiguration()
        for (scheme, handler) in configuration.urlSchemeHandlers {
            viewConfiguration.setURLSchemeHandler(SchemeHandlerBridge(handler), forURLScheme: scheme.rawValue)
        }
        webView = WKWebView(frame: .zero, configuration: viewConfiguration)
        let bridge = WebPageBridge(
            decider: decider, presenter: presenter, preferences: configuration.defaultNavigationPreferences,
            sensors: configuration.deviceSensorAuthorization)
        self.bridge = bridge
        bridge.page = self
        webView.navigationDelegate = bridge
        webView.uiDelegate = bridge
    }

    deinit {
        let activeStreams = streams
        Task { @MainActor in
            activeStreams.close()
        }
    }

    @usableFromInline internal nonisolated static func defaultConfiguration() -> WebPage.Configuration {
        MainActor.assumeIsolated { Configuration() }
    }

    public convenience init(
        configuration: WebPage.Configuration = WebPage.defaultConfiguration(),
        navigationDecider: some NavigationDeciding, dialogPresenter: some DialogPresenting
    ) {
        self.init(configuration: configuration, decider: navigationDecider, presenter: dialogPresenter)
    }

    public convenience init(
        configuration: WebPage.Configuration = WebPage.defaultConfiguration(),
        dialogPresenter: some DialogPresenting
    ) {
        self.init(configuration: configuration, decider: nil, presenter: dialogPresenter)
    }

    public convenience init(
        configuration: WebPage.Configuration = WebPage.defaultConfiguration(),
        navigationDecider: some NavigationDeciding
    ) {
        self.init(configuration: configuration, decider: navigationDecider, presenter: nil)
    }

    public convenience init(configuration: WebPage.Configuration = WebPage.defaultConfiguration()) {
        self.init(configuration: configuration, decider: nil, presenter: nil)
    }

    func pageChanged() {
        registrar.withMutation(of: self, keyPath: \.url) {}
        registrar.withMutation(of: self, keyPath: \.title) {}
        registrar.withMutation(of: self, keyPath: \.isLoading) {}
        registrar.withMutation(of: self, keyPath: \.estimatedProgress) {}
        registrar.withMutation(of: self, keyPath: \.backForwardList) {}
        registrar.withMutation(of: self, keyPath: \.hasOnlySecureContent) {}
        registrar.withMutation(of: self, keyPath: \.serverTrust) {}
    }

    public var backForwardList: WebPage.BackForwardList {
        registrar.access(self, keyPath: \.backForwardList)
        return WebPage.BackForwardList(webView.backForwardList)
    }

    public var navigations: some AsyncSequence<WebPage.NavigationEvent, any Error> {
        streams.listen()
    }

    public var url: URL? {
        registrar.access(self, keyPath: \.url)
        return webView.url
    }

    public var title: String {
        registrar.access(self, keyPath: \.title)
        return webView.title ?? ""
    }

    public var estimatedProgress: Double {
        registrar.access(self, keyPath: \.estimatedProgress)
        return webView.estimatedProgress
    }

    public var isLoading: Bool {
        registrar.access(self, keyPath: \.isLoading)
        return webView.isLoading
    }

    public var serverTrust: SecTrust? {
        registrar.access(self, keyPath: \.serverTrust)
        return webView.serverTrust
    }

    public var qualifiedServerTrust: SecTrust? {
        // No certificate is checked for legal qualification here.
        nil
    }

    public var hasOnlySecureContent: Bool {
        registrar.access(self, keyPath: \.hasOnlySecureContent)
        return webView.hasOnlySecureContent
    }

    public var isWritingToolsActive: Bool {
        false
    }

    public var isBlockedByScreenTime: Bool {
        false
    }

    public var fullscreenState: WebPage.FullscreenState {
        .notInFullscreen
    }

    public var cameraCaptureState: WKMediaCaptureState {
        .none
    }

    public var microphoneCaptureState: WKMediaCaptureState {
        .none
    }

    public var mediaType: WebPage.CSSMediaType? {
        get {
            registrar.access(self, keyPath: \.mediaType)
            return webView.mediaType.map { WebPage.CSSMediaType(rawValue: $0) }
        }
        set {
            registrar.withMutation(of: self, keyPath: \.mediaType) { webView.mediaType = newValue?.rawValue }
        }
    }

    public var customUserAgent: String? {
        get {
            registrar.access(self, keyPath: \.customUserAgent)
            return webView.customUserAgent
        }
        set {
            registrar.withMutation(of: self, keyPath: \.customUserAgent) { webView.customUserAgent = newValue }
        }
    }

    public var isInspectable: Bool {
        get {
            registrar.access(self, keyPath: \.isInspectable)
            return webView.isInspectable
        }
        set {
            registrar.withMutation(of: self, keyPath: \.isInspectable) { webView.isInspectable = newValue }
        }
    }

    private func navigate(
        _ start: () -> WKNavigation?
    ) -> AsyncThrowingStream<WebPage.NavigationEvent, any Error> {
        guard let navigation = start() else {
            pageChanged()
            return NavigationStreams.finishedStream()
        }
        let stream = streams.begin(for: navigation)
        pageChanged()
        return stream
    }

    @discardableResult
    public func load(_ url: URL?) -> some AsyncSequence<WebPage.NavigationEvent, any Error> {
        guard let url else {
            pageChanged()
            return NavigationStreams.failedStream(.invalidURL)
        }
        return navigate { webView.load(URLRequest(url: url)) }
    }

    @discardableResult
    public func load(_ request: URLRequest) -> some AsyncSequence<WebPage.NavigationEvent, any Error> {
        navigate { webView.load(request) }
    }

    @discardableResult
    public func load(
        _ data: Data, mimeType: String, characterEncoding: String.Encoding, baseURL: URL
    ) -> some AsyncSequence<WebPage.NavigationEvent, any Error> {
        let encodingName =
            switch characterEncoding {
            case .utf16, .utf16BigEndian, .utf16LittleEndian: "utf-16"
            case .ascii: "us-ascii"
            case .isoLatin1: "iso-8859-1"
            case .windowsCP1252: "windows-1252"
            default: "utf-8"
            }
        return navigate {
            webView.load(data, mimeType: mimeType, characterEncodingName: encodingName, baseURL: baseURL)
        }
    }

    @discardableResult
    public func load(
        html: String, baseURL: URL = Foundation.URL(string: "about:blank")!
    ) -> some AsyncSequence<WebPage.NavigationEvent, any Error> {
        navigate { webView.loadHTMLString(html, baseURL: baseURL) }
    }

    @discardableResult
    public func load(
        simulatedRequest request: URLRequest, response: URLResponse, responseData: Data
    ) -> some AsyncSequence<WebPage.NavigationEvent, any Error> {
        navigate { webView.loadSimulatedRequest(request, response: response, responseData: responseData) }
    }

    @discardableResult
    public func load(
        simulatedRequest request: URLRequest, responseHTML htmlString: String
    ) -> some AsyncSequence<WebPage.NavigationEvent, any Error> {
        navigate { webView.loadSimulatedRequest(request, responseHTML: htmlString) }
    }

    @discardableResult
    public func load(_ item: WebPage.BackForwardList.Item) -> some AsyncSequence<WebPage.NavigationEvent, any Error> {
        navigate { webView.go(to: item.wrapped) }
    }

    @discardableResult
    public func reload(fromOrigin: Bool = false) -> some AsyncSequence<WebPage.NavigationEvent, any Error> {
        navigate { fromOrigin ? webView.reloadFromOrigin() : webView.reload() }
    }

    public func stopLoading() {
        webView.stopLoading()
        pageChanged()
    }

    @discardableResult
    public func callJavaScript(
        _ functionBody: String, arguments: [String: Any] = [:], in frame: WebPage.FrameInfo? = nil,
        contentWorld: WKContentWorld? = nil
    ) async throws -> sending Any? {
        nonisolated(unsafe) let answer = try await webView.callAsyncJavaScript(
            functionBody, arguments: arguments, in: frame?.wrapped, contentWorld: contentWorld ?? .page)
        return answer
    }

    // The page shows as text only, so it never has media playing or a camera or microphone open.
    public func pauseAllMediaPlayback() async {}

    public func mediaPlaybackState() async -> WKMediaPlaybackState {
        .none
    }

    public func setAllMediaPlaybackSuspended(_ suspended: Bool) async {}

    public func closeAllMediaPresentations() async {}

    public func setCameraCaptureState(_ state: WKMediaCaptureState) async {}

    public func setMicrophoneCaptureState(_ state: WKMediaCaptureState) async {}
}

extension WebPage: nonisolated Observable {}
