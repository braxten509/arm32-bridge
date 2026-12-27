// Swift forms of the web view's script, export and search calls.
//
// Used by games that talk to the page they show.
// Uses the web view's Objective-C calls.
//
// Main parts, in order: calls with a result handler, then the same calls as async functions.

@_exported import WebKit
import Foundation

extension WKPDFConfiguration {
    @preconcurrency @MainActor public var rect: CGRect? {
        get { __rect.isNull ? nil : __rect }
        set { __rect = newValue ?? .null }
    }
}

extension WKWebView {
    @preconcurrency @MainActor public func callAsyncJavaScript(
        _ functionBody: String, arguments: [String: Any] = [:], in frame: WKFrameInfo? = nil,
        in contentWorld: WKContentWorld,
        completionHandler: (@MainActor @Sendable (Result<Any, any Error>) -> Void)? = nil
    ) {
        __callAsyncJavaScript(functionBody, arguments: arguments, inFrame: frame, in: contentWorld) { value, error in
            if let error {
                completionHandler?(.failure(error))
            } else {
                completionHandler?(.success(value as Any))
            }
        }
    }

    @preconcurrency @MainActor public func createPDF(
        configuration: WKPDFConfiguration = .init(),
        completionHandler: @escaping @MainActor @Sendable (Result<Data, any Error>) -> Void
    ) {
        __createPDF(with: configuration) { data, error in
            if let data {
                completionHandler(.success(data))
            } else {
                completionHandler(.failure(error ?? WKError(.unknown)))
            }
        }
    }

    @preconcurrency @MainActor public func createWebArchiveData(
        completionHandler: @escaping @MainActor @Sendable (Result<Data, any Error>) -> Void
    ) {
        __createWebArchiveData { data, error in
            let bytes: Data? = data
            if let bytes, error == nil {
                completionHandler(.success(bytes))
            } else {
                completionHandler(.failure(error ?? WKError(.unknown)))
            }
        }
    }

    @preconcurrency @MainActor public func evaluateJavaScript(
        _ javaScript: String, in frame: WKFrameInfo? = nil, in contentWorld: WKContentWorld,
        completionHandler: (@MainActor @Sendable (Result<Any, any Error>) -> Void)? = nil
    ) {
        __evaluateJavaScript(javaScript, inFrame: frame, in: contentWorld) { value, error in
            if let error {
                completionHandler?(.failure(error))
            } else {
                completionHandler?(.success(value as Any))
            }
        }
    }

    @preconcurrency @MainActor public func find(
        _ string: String, configuration: WKFindConfiguration = .init(),
        completionHandler: @escaping @MainActor @Sendable (WKFindResult) -> Void
    ) {
        __find(string, with: configuration, completionHandler: completionHandler)
    }
}

extension WKWebView {
    @MainActor @preconcurrency public func callAsyncJavaScript(
        _ functionBody: String, arguments: [String: Any] = [:], in frame: WKFrameInfo? = nil,
        contentWorld: WKContentWorld
    ) async throws -> Any? {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Any?, any Error>) in
            callAsyncJavaScript(functionBody, arguments: arguments, in: frame, in: contentWorld) { result in
                nonisolated(unsafe) let answer: Result<Any?, any Error> = result.map { $0 }
                continuation.resume(with: answer)
            }
        }
    }

    @MainActor @preconcurrency public func pdf(configuration: WKPDFConfiguration = .init()) async throws -> Data {
        try await withCheckedThrowingContinuation { continuation in
            createPDF(configuration: configuration) { continuation.resume(with: $0) }
        }
    }

    @MainActor @preconcurrency public func evaluateJavaScript(
        _ javaScript: String, in frame: WKFrameInfo? = nil, contentWorld: WKContentWorld
    ) async throws -> Any? {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Any?, any Error>) in
            evaluateJavaScript(javaScript, in: frame, in: contentWorld) { result in
                nonisolated(unsafe) let answer: Result<Any?, any Error> = result.map { $0 }
                continuation.resume(with: answer)
            }
        }
    }

    @MainActor @preconcurrency public func find(
        _ string: String, configuration: WKFindConfiguration = .init()
    ) async throws -> WKFindResult {
        await withCheckedContinuation { continuation in
            find(string, configuration: configuration) { continuation.resume(returning: $0) }
        }
    }
}
