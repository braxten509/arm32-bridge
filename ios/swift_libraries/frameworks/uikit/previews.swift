// Builds UIKit preview pages and loads named assets.
//
// Used by preview declarations and asset catalog references.
// Uses DeveloperToolsSupport and UIKit asset loaders.
//
// Main parts, in order: catalog resources and preview creation.

import Foundation
import DeveloperToolsSupport

extension UIColor {
    public convenience init(resource: ColorResource) {
        self.init(named: resource.name, in: resource.bundle, compatibleWith: nil)!
    }
}

extension UIImage {
    public convenience init(resource: ImageResource) {
        self.init(named: resource.name, in: resource.bundle, compatibleWith: nil)!
    }
}

extension DeveloperToolsSupport.Preview {
    @MainActor public init(
        _ name: String? = nil, traits: PreviewTrait<ViewTraits>...,
        body: @escaping @MainActor () -> UIView
    ) {
        self.init(name: name, traits: traits, pages: [{ body() }])
    }

    @MainActor public init<T>(
        _ name: String? = nil, traits: PreviewTrait<ViewTraits>..., arguments: [T],
        @PreviewBodyBuilder<UIView> body: @escaping @MainActor (T) -> UIView
    ) {
        self.init(name: name, traits: traits, pages: arguments.map { argument in { body(argument) } })
    }

    @MainActor public init(
        _ name: String? = nil, traits: PreviewTrait<ViewTraits>...,
        body: @escaping @MainActor () -> UIViewController
    ) {
        self.init(name: name, traits: traits, pages: [{ body() }])
    }

    @MainActor public init<T>(
        _ name: String? = nil, traits: PreviewTrait<ViewTraits>..., arguments: [T],
        @PreviewBodyBuilder<UIViewController> body: @escaping @MainActor (T) -> UIViewController
    ) {
        self.init(name: name, traits: traits, pages: arguments.map { argument in { body(argument) } })
    }

}

