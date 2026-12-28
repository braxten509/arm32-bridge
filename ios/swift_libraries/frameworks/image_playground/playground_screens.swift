// Image Playground's sheet and view controller; a program that shows them anyway is told the person cancelled.
//
// Used by apps with SwiftUI or UIKit screens.
// Uses the values beside this file, SwiftUI and UIKit.
//
// Main parts, in order: the view controller, the sheet modifiers, then the other modifiers and environment values.

import Foundation
import SwiftUI
import UIKit

@MainActor @preconcurrency
public class ImagePlaygroundViewController: UIViewController {
    public var allowedGenerationStyles: [ImagePlaygroundStyle] = ImagePlaygroundStyle.all
    public var selectedGenerationStyle: ImagePlaygroundStyle = .animation
    public var options = ImagePlaygroundOptions()
    public var personalizationPolicy: ImagePlaygroundPersonalizationPolicy = .automatic
    @objc public var sourceImage: UIImage?
    @objc weak public var delegate: (any ImagePlaygroundViewController.Delegate)?
    public var concepts: [ImagePlaygroundConcept] = []

    @objc convenience dynamic public init() {
        self.init(nibName: nil, bundle: nil)
    }

    @objc override dynamic public var modalPresentationStyle: UIModalPresentationStyle {
        get { super.modalPresentationStyle }
        set { super.modalPresentationStyle = newValue }
    }

    @objc override dynamic public var preferredContentSize: CGSize {
        get { super.preferredContentSize }
        set { super.preferredContentSize = newValue }
    }

    @objc override dynamic public var isModalInPresentation: Bool {
        get { super.isModalInPresentation }
        set { super.isModalInPresentation = newValue }
    }

    @objc override dynamic public func viewDidLoad() {
        super.viewDidLoad()
        // On the next turn, as the screen is not yet up while it loads.
        Task { [weak self] in
            guard let self else { return }
            self.delegate?.imagePlaygroundViewControllerDidCancel?(self)
            self.dismiss(animated: false)
        }
    }

    @objc override dynamic public func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
    }
}

extension ImagePlaygroundViewController {
    @objc(available) nonisolated dynamic public class var isAvailable: Bool { false }

    @objc(ImageGenerationViewControllerDelegate) public protocol Delegate: NSObjectProtocol {
        @objc @MainActor func imagePlaygroundViewController(
            _ imagePlaygroundViewController: ImagePlaygroundViewController, didCreateImageAt imageURL: URL)

        @MainActor @objc optional func imagePlaygroundViewController(
            _ imagePlaygroundViewController: ImagePlaygroundViewController,
            didCreate adaptiveImageGlyph: NSAdaptiveImageGlyph)

        @MainActor @objc optional func imagePlaygroundViewControllerDidCancel(
            _ imagePlaygroundViewController: ImagePlaygroundViewController)
    }
}

/// Carries the app's binding and closure to the sheet's task.
private struct Sheet: @unchecked Sendable {
    let isPresented: Binding<Bool>
    let onCancellation: (() -> Void)?
}

extension View {
    /// The sheet that can't be shown: it is closed at once and counted as cancelled.
    nonisolated fileprivate func refusedSheet(
        _ isPresented: Binding<Bool>, _ onCancellation: (() -> Void)?
    ) -> some View {
        let sheet = Sheet(isPresented: isPresented, onCancellation: onCancellation)
        return task(id: isPresented.wrappedValue) {
            await MainActor.run {
                guard sheet.isPresented.wrappedValue else { return }
                sheet.isPresented.wrappedValue = false
                sheet.onCancellation?()
            }
        }
    }

    @MainActor @preconcurrency public func imagePlaygroundSheet(
        isPresented: Binding<Bool>, concepts: [ImagePlaygroundConcept] = [], sourceImage: Image? = nil,
        onCompletion: @escaping (URL) -> Void, onCancellation: (() -> Void)? = nil
    ) -> some View {
        refusedSheet(isPresented, onCancellation)
    }

    @MainActor @preconcurrency public func imagePlaygroundSheet(
        isPresented: Binding<Bool>, concepts: [ImagePlaygroundConcept] = [], sourceImage: Image? = nil,
        onCompletion: @escaping (URL) -> Void,
        onAdaptiveImageGlyphCreation: @escaping (_ imageGlyph: NSAdaptiveImageGlyph) -> Void,
        onCancellation: (() -> Void)? = nil
    ) -> some View {
        refusedSheet(isPresented, onCancellation)
    }

    @MainActor @preconcurrency public func imagePlaygroundSheet(
        isPresented: Binding<Bool>, concepts: [ImagePlaygroundConcept] = [], sourceImageURL: URL,
        onCompletion: @escaping (_ url: URL) -> Void, onCancellation: (() -> Void)? = nil
    ) -> some View {
        refusedSheet(isPresented, onCancellation)
    }

    @MainActor @preconcurrency public func imagePlaygroundSheet(
        isPresented: Binding<Bool>, concepts: [ImagePlaygroundConcept] = [], sourceImageURL: URL,
        onCompletion: @escaping (_ url: URL) -> Void,
        onAdaptiveImageGlyphCreation: @escaping (_ imageGlyph: NSAdaptiveImageGlyph) -> Void,
        onCancellation: (() -> Void)? = nil
    ) -> some View {
        refusedSheet(isPresented, onCancellation)
    }

    @MainActor @preconcurrency public func imagePlaygroundSheet(
        isPresented: Binding<Bool>, concept: String, sourceImageURL: URL,
        onCompletion: @escaping (_ url: URL) -> Void, onCancellation: (() -> Void)? = nil
    ) -> some View {
        refusedSheet(isPresented, onCancellation)
    }

    @MainActor @preconcurrency public func imagePlaygroundSheet(
        isPresented: Binding<Bool>, concept: String, sourceImageURL: URL,
        onCompletion: @escaping (_ url: URL) -> Void,
        onAdaptiveImageGlyphCreation: @escaping (_ imageGlyph: NSAdaptiveImageGlyph) -> Void,
        onCancellation: (() -> Void)? = nil
    ) -> some View {
        refusedSheet(isPresented, onCancellation)
    }

    @MainActor @preconcurrency public func imagePlaygroundSheet(
        isPresented: Binding<Bool>, concept: String, sourceImage: Image? = nil,
        onCompletion: @escaping (_ url: URL) -> Void, onCancellation: (() -> Void)? = nil
    ) -> some View {
        refusedSheet(isPresented, onCancellation)
    }

    @MainActor @preconcurrency public func imagePlaygroundSheet(
        isPresented: Binding<Bool>, concept: String, sourceImage: Image? = nil,
        onCompletion: @escaping (_ url: URL) -> Void,
        onAdaptiveImageGlyphCreation: @escaping (_ imageGlyph: NSAdaptiveImageGlyph) -> Void,
        onCancellation: (() -> Void)? = nil
    ) -> some View {
        refusedSheet(isPresented, onCancellation)
    }

    nonisolated public func imagePlaygroundGenerationStyle(
        _ style: ImagePlaygroundStyle, in allowedStyles: [ImagePlaygroundStyle] = ImagePlaygroundStyle.all
    ) -> some View {
        environment(\.playgroundStyle, style).environment(\.playgroundAllowedStyles, allowedStyles)
    }

    nonisolated public func imagePlaygroundOptions(
        _ options: ImagePlaygroundOptions = ImagePlaygroundOptions()
    ) -> some View {
        environment(\.playgroundOptions, options)
    }

    nonisolated public func imagePlaygroundPersonalizationPolicy(
        _ policy: ImagePlaygroundPersonalizationPolicy = .automatic
    ) -> some View {
        environment(\.playgroundPolicy, policy)
    }
}

private struct PlaygroundStyleKey: EnvironmentKey {
    static var defaultValue: ImagePlaygroundStyle { .animation }
}

private struct PlaygroundAllowedStylesKey: EnvironmentKey {
    static var defaultValue: [ImagePlaygroundStyle] { ImagePlaygroundStyle.all }
}

private struct PlaygroundOptionsKey: EnvironmentKey {
    static var defaultValue: ImagePlaygroundOptions { ImagePlaygroundOptions() }
}

private struct PlaygroundPolicyKey: EnvironmentKey {
    static var defaultValue: ImagePlaygroundPersonalizationPolicy { .automatic }
}

extension EnvironmentValues {
    fileprivate var playgroundStyle: ImagePlaygroundStyle {
        get { self[PlaygroundStyleKey.self] }
        set { self[PlaygroundStyleKey.self] = newValue }
    }

    fileprivate var playgroundAllowedStyles: [ImagePlaygroundStyle] {
        get { self[PlaygroundAllowedStylesKey.self] }
        set { self[PlaygroundAllowedStylesKey.self] = newValue }
    }

    fileprivate var playgroundOptions: ImagePlaygroundOptions {
        get { self[PlaygroundOptionsKey.self] }
        set { self[PlaygroundOptionsKey.self] = newValue }
    }

    fileprivate var playgroundPolicy: ImagePlaygroundPersonalizationPolicy {
        get { self[PlaygroundPolicyKey.self] }
        set { self[PlaygroundPolicyKey.self] = newValue }
    }

    public var supportsImagePlayground: Bool { false }

    public var imagePlaygroundAllowedGenerationStyles: [ImagePlaygroundStyle] { playgroundAllowedStyles }

    public var imagePlaygroundSelectedGenerationStyle: ImagePlaygroundStyle { playgroundStyle }

    public var imagePlaygroundOptions: ImagePlaygroundOptions { playgroundOptions }

    public var imagePlaygroundPersonalizationPolicy: ImagePlaygroundPersonalizationPolicy { playgroundPolicy }
}
