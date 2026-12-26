// Loads a picture for as long as its view needs the request.
//
// Used by views that show an image from a URL.
// Uses URLSession to load bytes and UIKit to read the picture.
//
// Main parts, in order: loading states, view initializers, and request lifetime.

import CoreGraphics
import Foundation
import UIKit

public enum AsyncImagePhase {
    case empty
    case success(Image)
    case failure(any Error)

    public var image: Image? {
        if case let .success(image) = self { return image }
        return nil
    }
    public var error: (any Error)? {
        if case let .failure(error) = self { return error }
        return nil
    }
}

nonisolated public struct _AsyncImageConditionalContent<Content: View, Placeholder: View>: View {
    let content: Content?
    let placeholder: () -> Placeholder

    @ViewBuilder public var body: some View {
        if let content { content } else { placeholder() }
    }
}

nonisolated public struct AsyncImage<Content: View>: View {
    private let request: URLRequest?
    private let scale: CGFloat
    private let transaction: Transaction
    private let content: (AsyncImagePhase) -> Content

    public init(
        url: URL?, scale: CGFloat = 1, transaction: Transaction = Transaction(),
        @ViewBuilder content: @escaping (AsyncImagePhase) -> Content
    ) {
        self.init(request: url.map { URLRequest(url: $0) }, scale: scale, transaction: transaction, content: content)
    }

    public init(
        request: URLRequest?, scale: CGFloat = 1, transaction: Transaction = Transaction(),
        @ViewBuilder content: @escaping (AsyncImagePhase) -> Content
    ) {
        (self.request, self.scale, self.transaction, self.content) = (request, scale, transaction, content)
    }

    public init<Loaded: View, Placeholder: View>(
        url: URL?, scale: CGFloat = 1, @ViewBuilder content: @escaping (Image) -> Loaded,
        @ViewBuilder placeholder: @escaping () -> Placeholder
    ) where Content == _AsyncImageConditionalContent<Loaded, Placeholder> {
        self.init(request: url.map { URLRequest(url: $0) }, scale: scale, content: content, placeholder: placeholder)
    }

    public init<Loaded: View, Placeholder: View>(
        request: URLRequest?, scale: CGFloat = 1, @ViewBuilder content: @escaping (Image) -> Loaded,
        @ViewBuilder placeholder: @escaping () -> Placeholder
    ) where Content == _AsyncImageConditionalContent<Loaded, Placeholder> {
        self.init(request: request, scale: scale) { phase in
            _AsyncImageConditionalContent(content: phase.image.map(content), placeholder: placeholder)
        }
    }

    public init(url: URL?, scale: CGFloat = 1) where Content == Image {
        self.init(request: url.map { URLRequest(url: $0) }, scale: scale) { phase in
            phase.image ?? Image(uiImage: UIImage())
        }
    }
    public init(request: URLRequest, scale: CGFloat = 1) where Content == Image {
        self.init(request: Optional(request), scale: scale) { phase in
            phase.image ?? Image(uiImage: UIImage())
        }
    }

    public var body: some View {
        LoadingPicture(request: request, scale: scale, transaction: transaction, content: content)
    }
}

private final class PictureLoad {
    let request: URLRequest?
    let scale: CGFloat
    var phase = AsyncImagePhase.empty
    var task: URLSessionDataTask?

    init(_ request: URLRequest?, _ scale: CGFloat) { (self.request, self.scale) = (request, scale) }
    deinit { task?.cancel() }
}

private struct AsyncImageSessionKey: EnvironmentKey {
    static var defaultValue: URLSession { .shared }
}

private extension EnvironmentValues {
    var asyncPictureSession: URLSession {
        get { self[AsyncImageSessionKey.self] }
        set { self[AsyncImageSessionKey.self] = newValue }
    }
}

extension View {
    nonisolated public func asyncImageURLSession(_ urlSession: URLSession) -> some View {
        environment(\.asyncPictureSession, urlSession)
    }
}

private struct LoadingPicture<Content: View>: View {
    let request: URLRequest?
    let scale: CGFloat
    let transaction: Transaction
    let content: (AsyncImagePhase) -> Content
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        onMain {
            let value = view.value
            let node = inputs.node
            let session = inputs.environment[AsyncImageSessionKey.self]
            let previous = node.kept["picture load"] as? PictureLoad
            let load: PictureLoad
            if let previous, previous.request == value.request, previous.scale == value.scale {
                load = previous
            } else {
                previous?.task?.cancel()
                load = PictureLoad(value.request, value.scale)
                node.kept["picture load"] = load
                node.updates.afterwards { [weak node, weak load] in
                    guard let node, !node.isGone, let load, let request = load.request,
                        node.kept["picture load"] as? PictureLoad === load
                    else { return }
                    load.task = session.dataTask(with: request) { [weak node, weak load] data, response, error in
                        DispatchQueue.main.async {
                            guard let node, !node.isGone, let load,
                                node.kept["picture load"] as? PictureLoad === load
                            else { return }
                            let phase: AsyncImagePhase
                            if let error {
                                phase = .failure(error)
                            } else if let response = response as? HTTPURLResponse,
                                !(200..<300).contains(response.statusCode)
                            {
                                phase = .failure(URLError(.badServerResponse))
                            } else if let data, let image = UIImage(data: data, scale: max(load.scale, 0.01)) {
                                phase = .success(Image(uiImage: image))
                            } else {
                                phase = .failure(URLError(.cannotDecodeContentData))
                            }
                            load.task = nil
                            withTransaction(value.transaction) {
                                load.phase = phase
                                node.becomeStale()
                            }
                        }
                    }
                    load.task?.resume()
                }
            }
            return make(node.reading { value.content(load.phase) }, "image phase", inputs)
        }
    }
}
