// Carries the web view's news to a web page: navigation events, dialogs and the game's schemes.
//
// Used by the web page of this folder.
// Uses the protocols a game gave the page.
//
// Main parts, in order: the event streams, the delegate, and the scheme handler.

import Foundation

@MainActor final class NavigationStreams {
    typealias Stream = AsyncThrowingStream<WebPage.NavigationEvent, any Error>

    private var current: Stream.Continuation?
    private var listeners: [UUID: Stream.Continuation] = [:]
    private var started = false

    func begin() -> Stream {
        current?.finish(throwing: WebPage.NavigationError.failedProvisionalNavigation(URLError(.cancelled)))
        let pair = Stream.makeStream()
        current = pair.continuation
        started = false
        return pair.stream
    }

    func listen() -> Stream {
        let pair = Stream.makeStream()
        let name = UUID()
        listeners[name] = pair.continuation
        pair.continuation.onTermination = { [weak self] _ in
            Task { @MainActor in self?.listeners[name] = nil }
        }
        return pair.stream
    }

    private func yield(_ event: WebPage.NavigationEvent) {
        current?.yield(event)
        for listener in listeners.values {
            listener.yield(event)
        }
    }

    func send(_ event: WebPage.NavigationEvent) {
        if event == .startedProvisionalNavigation {
            started = true
        } else if !started {
            started = true
            yield(.startedProvisionalNavigation)
        }
        yield(event)
        if event == .finished {
            current?.finish()
            current = nil
            started = false
        }
    }

    func fail(_ error: WebPage.NavigationError) {
        current?.finish(throwing: error)
        current = nil
        started = false
        let ended = listeners.values
        listeners = [:]
        for listener in ended {
            listener.finish(throwing: error)
        }
    }
}

@MainActor final class WebPageBridge: NSObject, WKNavigationDelegate, WKUIDelegate {
    weak var page: WebPage?
    private var decider: (any WebPage.NavigationDeciding)?
    private let presenter: (any WebPage.DialogPresenting)?
    private let preferences: WebPage.NavigationPreferences
    private let sensors: WebPage.DeviceSensorAuthorization
    private var replacingRequest = false

    init(
        decider: (any WebPage.NavigationDeciding)?, presenter: (any WebPage.DialogPresenting)?,
        preferences: WebPage.NavigationPreferences, sensors: WebPage.DeviceSensorAuthorization
    ) {
        self.decider = decider
        self.presenter = presenter
        self.preferences = preferences
        self.sensors = sensors
        super.init()
    }

    private func replacement(
        for request: URLRequest, preferences chosen: WebPage.NavigationPreferences
    ) -> URLRequest? {
        if let alternate = chosen.alternateRequest, alternate.url != request.url {
            return alternate
        }
        if let referrer = chosen.overrideReferrer, request.value(forHTTPHeaderField: "Referer") != referrer {
            var changed = request
            changed.setValue(referrer, forHTTPHeaderField: "Referer")
            return changed
        }
        return nil
    }

    func webView(
        _ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction,
        preferences offered: WKWebpagePreferences
    ) async -> (WKNavigationActionPolicy, WKWebpagePreferences) {
        var chosen = preferences
        var policy = WKNavigationActionPolicy.allow
        if var working = decider {
            let action = WebPage.NavigationAction(wrapped: navigationAction)
            policy = await working.decidePolicy(for: action, preferences: &chosen)
            decider = working
        }
        chosen.apply(to: offered)
        if policy == .allow, let other = replacement(for: navigationAction.request, preferences: chosen) {
            replacingRequest = true
            _ = webView.load(other)
            return (.cancel, offered)
        }
        return (policy, offered)
    }

    func webView(
        _ webView: WKWebView, decidePolicyFor navigationResponse: WKNavigationResponse
    ) async -> WKNavigationResponsePolicy {
        guard var working = decider else {
            return navigationResponse.canShowMIMEType ? .allow : .cancel
        }
        let policy = await working.decidePolicy(for: WebPage.NavigationResponse(wrapped: navigationResponse))
        decider = working
        return policy
    }

    func webView(
        _ webView: WKWebView, didReceive challenge: URLAuthenticationChallenge
    ) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
        guard var working = decider else { return (.performDefaultHandling, nil) }
        let answer = await working.decideAuthenticationChallengeDisposition(for: challenge)
        decider = working
        return answer
    }

    private func report(_ event: WebPage.NavigationEvent) {
        page?.streams.send(event)
        page?.pageChanged()
    }

    private func report(_ error: any Error) {
        if replacingRequest, (error as NSError).code == NSURLErrorCancelled {
            replacingRequest = false
            return
        }
        page?.streams.fail(.failedProvisionalNavigation(error))
        page?.pageChanged()
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        report(.startedProvisionalNavigation)
    }

    func webView(_ webView: WKWebView, didReceiveServerRedirectForProvisionalNavigation navigation: WKNavigation!) {
        report(.receivedServerRedirect)
    }

    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
        report(.committed)
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        report(.finished)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: any Error) {
        report(error)
    }

    func webView(
        _ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: any Error
    ) {
        report(error)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        page?.streams.fail(.webContentProcessTerminated)
        page?.pageChanged()
    }

    func webView(
        _ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String,
        initiatedByFrame frame: WKFrameInfo
    ) async {
        await presenter?.handleJavaScriptAlert(message: message, initiatedBy: WebPage.FrameInfo(wrapped: frame))
    }

    func webView(
        _ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String,
        initiatedByFrame frame: WKFrameInfo
    ) async -> Bool {
        let answer = await presenter?.handleJavaScriptConfirm(
            message: message, initiatedBy: WebPage.FrameInfo(wrapped: frame))
        return answer == .ok
    }

    func webView(
        _ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?,
        initiatedByFrame frame: WKFrameInfo
    ) async -> String? {
        let answer = await presenter?.handleJavaScriptPrompt(
            message: prompt, defaultText: defaultText, initiatedBy: WebPage.FrameInfo(wrapped: frame))
        guard case .ok(let text) = answer else { return nil }
        return text
    }

    func webView(
        _ webView: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters,
        initiatedByFrame frame: WKFrameInfo
    ) async -> [URL]? {
        let answer = await presenter?.handleFileInputPrompt(
            parameters: parameters, initiatedBy: WebPage.FrameInfo(wrapped: frame))
        guard case .selected(let files) = answer else { return nil }
        return files
    }

    func webView(
        _ webView: WKWebView, requestMediaCapturePermissionFor origin: WKSecurityOrigin,
        initiatedByFrame frame: WKFrameInfo, type: WKMediaCaptureType
    ) async -> WKPermissionDecision {
        await sensors.decide(.mediaCapture(type), WebPage.FrameInfo(wrapped: frame), origin)
    }

    func webView(
        _ webView: WKWebView, requestDeviceOrientationAndMotionPermissionFor origin: WKSecurityOrigin,
        initiatedByFrame frame: WKFrameInfo
    ) async -> WKPermissionDecision {
        await sensors.decide(.deviceOrientationAndMotion, WebPage.FrameInfo(wrapped: frame), origin)
    }
}

@MainActor final class SchemeHandlerBridge: NSObject, WKURLSchemeHandler {
    private let handler: any URLSchemeHandler
    private var running: [ObjectIdentifier: Task<Void, Never>] = [:]

    init(_ handler: any URLSchemeHandler) {
        self.handler = handler
        super.init()
    }

    private func answer<Handler: URLSchemeHandler>(
        _ handler: Handler, _ task: any WKURLSchemeTask
    ) -> Task<Void, Never> {
        let replies = handler.reply(for: task.request)
        return Task { @MainActor in
            do {
                for try await reply in replies {
                    if Task.isCancelled {
                        return
                    }
                    switch reply {
                    case .response(let response): task.didReceive(response)
                    case .data(let data): task.didReceive(data)
                    }
                }
                if !Task.isCancelled {
                    task.didFinish()
                }
            } catch {
                if !Task.isCancelled {
                    task.didFailWithError(error)
                }
            }
        }
    }

    func webView(_ webView: WKWebView, start urlSchemeTask: any WKURLSchemeTask) {
        running[ObjectIdentifier(urlSchemeTask)] = answer(handler, urlSchemeTask)
    }

    func webView(_ webView: WKWebView, stop urlSchemeTask: any WKURLSchemeTask) {
        running.removeValue(forKey: ObjectIdentifier(urlSchemeTask))?.cancel()
    }
}
