// What a web page reports: its history, frames, navigations, events and errors.
//
// Used by the web page of this folder and by the protocols games implement for it.
// Uses the web view's Objective-C objects.
//
// Main parts, in order: history, frames, navigation objects, events, errors and dialog answers.

import Foundation
import UIKit

extension WebPage {
    @MainActor public struct BackForwardList: Equatable, Sendable {
        public struct Item: Equatable, Identifiable, Sendable {
            public struct ID: Hashable, Sendable {
                let value: ObjectIdentifier
            }

            public let id: WebPage.BackForwardList.Item.ID
            public let title: String?
            public let url: URL
            public let initialURL: URL
            let wrapped: WKBackForwardListItem

            @MainActor init(_ item: WKBackForwardListItem) {
                id = ID(value: ObjectIdentifier(item))
                title = item.title
                url = item.url
                initialURL = item.initialURL
                wrapped = item
            }

            public static func == (lhs: WebPage.BackForwardList.Item, rhs: WebPage.BackForwardList.Item) -> Bool {
                lhs.id == rhs.id && lhs.title == rhs.title && lhs.url == rhs.url && lhs.initialURL == rhs.initialURL
            }
        }

        public let backList: [WebPage.BackForwardList.Item]
        public let currentItem: WebPage.BackForwardList.Item?
        public let forwardList: [WebPage.BackForwardList.Item]

        init(_ list: WKBackForwardList) {
            backList = list.backList.map { Item($0) }
            currentItem = list.currentItem.map { Item($0) }
            forwardList = list.forwardList.map { Item($0) }
        }

        public subscript(index: Int) -> WebPage.BackForwardList.Item? {
            if index == 0 {
                return currentItem
            }
            if index > 0 {
                return index <= forwardList.count ? forwardList[index - 1] : nil
            }
            return -index <= backList.count ? backList[backList.count + index] : nil
        }

        public nonisolated static func == (a: WebPage.BackForwardList, b: WebPage.BackForwardList) -> Bool {
            a.backList == b.backList && a.currentItem == b.currentItem && a.forwardList == b.forwardList
        }
    }

    @MainActor public struct FrameInfo {
        let wrapped: WKFrameInfo

        public var isMainFrame: Bool {
            wrapped.isMainFrame
        }

        public var request: URLRequest {
            wrapped.request
        }

        public var securityOrigin: WKSecurityOrigin {
            wrapped.securityOrigin
        }
    }

    @MainActor public struct FormInfo {
        let target: WebPage.FrameInfo
        let source: WebPage.FrameInfo
        let address: URL
        let method: String
        let values: [String: String]

        public var targetFrame: WebPage.FrameInfo {
            target
        }

        public var sourceFrame: WebPage.FrameInfo {
            source
        }

        public var submissionURL: URL {
            address
        }

        public var httpMethod: String {
            method
        }

        public var formValues: [String: String] {
            values
        }
    }

    @MainActor public struct NavigationAction {
        let wrapped: WKNavigationAction

        /// The action as Objective-C has it, for the kits beside this one.
        @_spi(Kits) public var kitAction: WKNavigationAction { wrapped }

        public var source: WebPage.FrameInfo {
            WebPage.FrameInfo(wrapped: wrapped.sourceFrame)
        }

        public var target: WebPage.FrameInfo? {
            wrapped.targetFrame.map { WebPage.FrameInfo(wrapped: $0) }
        }

        public var navigationType: WKNavigationType {
            wrapped.navigationType
        }

        public var request: URLRequest {
            wrapped.request
        }

        public var shouldPerformDownload: Bool {
            wrapped.shouldPerformDownload
        }

        public var buttonNumber: UIEvent.ButtonMask {
            wrapped.buttonNumber
        }

        public var isContentRuleListRedirect: Bool {
            false
        }
    }

    @MainActor public struct NavigationResponse {
        let wrapped: WKNavigationResponse

        public var response: URLResponse {
            wrapped.response
        }

        public var canShowMimeType: Bool {
            wrapped.canShowMIMEType
        }
    }

    public enum NavigationEvent: Hashable, Sendable {
        case startedProvisionalNavigation
        case receivedServerRedirect
        case committed
        case finished
    }

    public enum NavigationError: Error {
        case failedProvisionalNavigation(any Error)
        case pageClosed
        case webContentProcessTerminated
        case invalidURL
    }

    public struct CSSMediaType: Hashable, RawRepresentable, Sendable {
        public static let all = WebPage.CSSMediaType(rawValue: "all")
        public static let screen = WebPage.CSSMediaType(rawValue: "screen")
        public static let print = WebPage.CSSMediaType(rawValue: "print")
        public let rawValue: String

        public init(rawValue: String) {
            self.rawValue = rawValue
        }
    }

    public enum FullscreenState: Hashable, Sendable {
        case enteringFullscreen
        case exitingFullscreen
        case inFullscreen
        case notInFullscreen
    }

    public enum JavaScriptConfirmResult: Hashable, Sendable {
        case ok
        case cancel
    }

    public enum JavaScriptPromptResult: Hashable, Sendable {
        case ok(String)
        case cancel
    }

    public enum FileInputPromptResult: Hashable, Sendable {
        case selected([URL])
        case cancel
    }

    public protocol DialogPresenting {
        @MainActor func handleJavaScriptAlert(message: String, initiatedBy frame: WebPage.FrameInfo) async
        @MainActor func handleJavaScriptConfirm(
            message: String, initiatedBy frame: WebPage.FrameInfo
        ) async -> WebPage.JavaScriptConfirmResult
        @MainActor func handleJavaScriptPrompt(
            message: String, defaultText: String?, initiatedBy frame: WebPage.FrameInfo
        ) async -> WebPage.JavaScriptPromptResult
        @MainActor func handleFileInputPrompt(
            parameters: WKOpenPanelParameters, initiatedBy frame: WebPage.FrameInfo
        ) async -> WebPage.FileInputPromptResult
    }

    public protocol NavigationDeciding {
        @MainActor mutating func decidePolicy(
            for action: WebPage.NavigationAction, preferences: inout WebPage.NavigationPreferences
        ) async -> WKNavigationActionPolicy
        @MainActor mutating func decidePolicy(
            for response: WebPage.NavigationResponse
        ) async -> WKNavigationResponsePolicy
        @MainActor mutating func decideAuthenticationChallengeDisposition(
            for challenge: URLAuthenticationChallenge
        ) async -> (URLSession.AuthChallengeDisposition, URLCredential?)
        @MainActor mutating func willSubmit(formInfo: WebPage.FormInfo) async
    }
}

extension WebPage.DialogPresenting {
    @MainActor public func handleJavaScriptAlert(message: String, initiatedBy frame: WebPage.FrameInfo) async {}

    @MainActor public func handleJavaScriptConfirm(
        message: String, initiatedBy frame: WebPage.FrameInfo
    ) async -> WebPage.JavaScriptConfirmResult {
        .cancel
    }

    @MainActor public func handleJavaScriptPrompt(
        message: String, defaultText: String?, initiatedBy frame: WebPage.FrameInfo
    ) async -> WebPage.JavaScriptPromptResult {
        .cancel
    }

    @MainActor public func handleFileInputPrompt(
        parameters: WKOpenPanelParameters, initiatedBy frame: WebPage.FrameInfo
    ) async -> WebPage.FileInputPromptResult {
        .cancel
    }
}

extension WebPage.NavigationDeciding {
    @MainActor public func decidePolicy(
        for action: WebPage.NavigationAction, preferences: inout WebPage.NavigationPreferences
    ) async -> WKNavigationActionPolicy {
        .allow
    }

    @MainActor public func decidePolicy(for response: WebPage.NavigationResponse) async -> WKNavigationResponsePolicy {
        response.canShowMimeType ? .allow : .cancel
    }

    @MainActor public func decideAuthenticationChallengeDisposition(
        for challenge: URLAuthenticationChallenge
    ) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
        (.performDefaultHandling, nil)
    }

    @MainActor public func willSubmit(formInfo: WebPage.FormInfo) async {}
}

extension WebPage.FormInfo: Sendable {}
extension WebPage.FrameInfo: Sendable {}
extension WebPage.NavigationAction: Sendable {}
extension WebPage.NavigationResponse: Sendable {}
