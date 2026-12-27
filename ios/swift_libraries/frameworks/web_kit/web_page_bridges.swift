// Carries the web view's news to a web page: navigation events, dialogs and the game's schemes.
//
// Used by the web page of this folder.
// Uses the protocols a game gave the page.
//
// Main parts, in order: the event streams, the delegate, and the scheme handler.

import Foundation

@MainActor final class NavigationStreams {
    typealias Stream = AsyncThrowingStream<WebPage.NavigationEvent, any Error>

    private struct Pending {
        let navigation: WKNavigation
        let continuation: Stream.Continuation
        let sequence: UInt64
        var started: Bool
    }

    private var pending: [ObjectIdentifier: Pending] = [:]
    private var listeners: [UUID: Stream.Continuation] = [:]
    private var untrackedStarted: Set<ObjectIdentifier> = []
    private var suppressedCancellations: [ObjectIdentifier: UInt64] = [:]
    private var nextSequence: UInt64 = 0

    static func finishedStream() -> Stream {
        Stream { $0.finish() }
    }

    static func failedStream(_ error: WebPage.NavigationError) -> Stream {
        Stream { $0.finish(throwing: error) }
    }

    struct ReplacedNavigation {
        let continuation: Stream.Continuation
        let sequence: UInt64
    }

    func begin(for navigation: WKNavigation) -> Stream {
        let pair = Stream.makeStream()
        let key = ObjectIdentifier(navigation)
        nextSequence += 1
        let sequence = nextSequence
        if let previous = pending.removeValue(forKey: key) {
            previous.continuation.finish(
                throwing: WebPage.NavigationError.failedProvisionalNavigation(URLError(.cancelled)))
        }
        let alreadyStarted = untrackedStarted.remove(key) != nil
        if alreadyStarted {
            pair.continuation.yield(.startedProvisionalNavigation)
        }
        pending[key] = Pending(
            navigation: navigation, continuation: pair.continuation, sequence: sequence, started: alreadyStarted)
        pair.continuation.onTermination = { [weak self] _ in
            Task { @MainActor in
                if self?.pending[key]?.sequence == sequence {
                    self?.pending.removeValue(forKey: key)
                }
            }
        }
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

    func beginReplacement() -> ReplacedNavigation? {
        guard let latest = pending.values.max(by: { $0.sequence < $1.sequence }) else { return nil }
        let oldKey = ObjectIdentifier(latest.navigation)
        pending.removeValue(forKey: oldKey)
        suppressedCancellations[oldKey] = latest.sequence
        return ReplacedNavigation(continuation: latest.continuation, sequence: latest.sequence)
    }

    func finishReplacement(_ replaced: ReplacedNavigation?, with replacement: WKNavigation?) {
        guard let replaced else { return }
        guard let replacement else {
            replaced.continuation.finish()
            return
        }
        let newKey = ObjectIdentifier(replacement)
        let sequence = replaced.sequence
        let alreadyStarted = untrackedStarted.remove(newKey) != nil
        if alreadyStarted {
            replaced.continuation.yield(.startedProvisionalNavigation)
        }
        pending[newKey] = Pending(
            navigation: replacement, continuation: replaced.continuation, sequence: sequence,
            started: alreadyStarted)
        replaced.continuation.onTermination = { [weak self] _ in
            Task { @MainActor in
                if self?.pending[newKey]?.sequence == sequence {
                    self?.pending.removeValue(forKey: newKey)
                }
            }
        }
    }

    func shouldIgnoreCancellation(for navigation: WKNavigation?) -> Bool {
        guard let navigation else { return false }
        return suppressedCancellations.removeValue(forKey: ObjectIdentifier(navigation)) != nil
    }

    private func broadcast(_ event: WebPage.NavigationEvent) {
        for listener in listeners.values {
            listener.yield(event)
        }
    }

    private func cancelOlder(before sequence: UInt64) {
        let staleKeys = pending.compactMap { key, entry in
            entry.sequence < sequence ? key : nil
        }
        for key in staleKeys {
            if let stale = pending.removeValue(forKey: key) {
                stale.continuation.finish(
                    throwing: WebPage.NavigationError.failedProvisionalNavigation(URLError(.cancelled)))
            }
        }
    }

    private func failListeners(_ error: WebPage.NavigationError) {
        let ended = Array(listeners.values)
        listeners.removeAll()
        for listener in ended {
            listener.finish(throwing: error)
        }
    }

    func send(_ event: WebPage.NavigationEvent, for navigation: WKNavigation?) {
        if let navigation {
            let key = ObjectIdentifier(navigation)
            if var entry = pending[key] {
                if event == .startedProvisionalNavigation {
                    entry.started = true
                } else if !entry.started {
                    entry.started = true
                    entry.continuation.yield(.startedProvisionalNavigation)
                    broadcast(.startedProvisionalNavigation)
                }
                entry.continuation.yield(event)
                broadcast(event)
                if event == .committed || event == .finished {
                    cancelOlder(before: entry.sequence)
                }
                if event == .finished {
                    pending.removeValue(forKey: key)
                    suppressedCancellations = suppressedCancellations.filter { $0.value > entry.sequence }
                    entry.continuation.finish()
                } else {
                    pending[key] = entry
                }
                return
            }
            if event == .startedProvisionalNavigation {
                untrackedStarted.insert(key)
            } else if !untrackedStarted.contains(key) {
                untrackedStarted.insert(key)
                broadcast(.startedProvisionalNavigation)
            }
            broadcast(event)
            if event == .finished {
                untrackedStarted.remove(key)
            }
            return
        }
        if let latest = pending.values.max(by: { $0.sequence < $1.sequence }) {
            send(event, for: latest.navigation)
            return
        }
        broadcast(event)
    }

    func fail(_ error: WebPage.NavigationError, for navigation: WKNavigation?) {
        if let navigation {
            let key = ObjectIdentifier(navigation)
            untrackedStarted.remove(key)
            if let entry = pending.removeValue(forKey: key) {
                entry.continuation.finish(throwing: error)
                let newerExists = pending.values.contains { $0.sequence > entry.sequence }
                if !newerExists {
                    failListeners(error)
                }
                return
            }
            if pending.isEmpty {
                failListeners(error)
            }
            return
        }
        let active = Array(pending.values)
        pending.removeAll()
        untrackedStarted.removeAll()
        suppressedCancellations.removeAll()
        for entry in active {
            entry.continuation.finish(throwing: error)
        }
        failListeners(error)
    }

    func close() {
        fail(.pageClosed, for: nil)
    }
}

@MainActor final class WebPageBridge: NSObject, WKNavigationDelegate, WKUIDelegate {
    weak var page: WebPage?
    private var decider: (any WebPage.NavigationDeciding)?
    private let presenter: (any WebPage.DialogPresenting)?
    private let preferences: WebPage.NavigationPreferences
    private let sensors: WebPage.DeviceSensorAuthorization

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
            let replaced = page?.streams.beginReplacement()
            let nextNavigation = webView.load(other)
            page?.streams.finishReplacement(replaced, with: nextNavigation)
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

    private func report(_ event: WebPage.NavigationEvent, for navigation: WKNavigation?) {
        page?.streams.send(event, for: navigation)
        page?.pageChanged()
    }

    private func report(_ error: any Error, for navigation: WKNavigation?) {
        if (error as NSError).code == NSURLErrorCancelled,
            page?.streams.shouldIgnoreCancellation(for: navigation) == true
        {
            return
        }
        page?.streams.fail(.failedProvisionalNavigation(error), for: navigation)
        page?.pageChanged()
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        report(.startedProvisionalNavigation, for: navigation)
    }

    func webView(_ webView: WKWebView, didReceiveServerRedirectForProvisionalNavigation navigation: WKNavigation!) {
        report(.receivedServerRedirect, for: navigation)
    }

    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
        report(.committed, for: navigation)
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        report(.finished, for: navigation)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: any Error) {
        report(error, for: navigation)
    }

    func webView(
        _ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: any Error
    ) {
        report(error, for: navigation)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        page?.streams.fail(.webContentProcessTerminated, for: nil)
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
