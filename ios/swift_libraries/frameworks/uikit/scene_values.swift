// Values of scenes and the app: when a scene may be thrown away, placements, and default roles.
//
// Used by apps that manage their windows.
// Uses the underlying scene, activation, and display link calls.
//
// Main parts, in order: destruction, geometry, activation, display links, and default app roles.

import Foundation
import CoreGraphics
import ObjectiveC
import QuartzCore

extension UIScene {
    public struct DestructionCondition: Hashable, Equatable, Sendable, CustomStringConvertible {
        let name: String

        public var description: String { name }
    }
}

private final class SceneChoices {
    var conditions: Set<UIScene.DestructionCondition> = []
}

private final class PlacementBox {
    let placement: any UIWindowScenePlacement
    init(_ placement: any UIWindowScenePlacement) { self.placement = placement }
}

private var conditionsKey: UInt8 = 0
private var placementKey: UInt8 = 0

extension UIScene {
    @MainActor @preconcurrency public var destructionConditions: Set<UIScene.DestructionCondition> {
        get { (objc_getAssociatedObject(self, &conditionsKey) as? SceneChoices)?.conditions ?? [] }
        set {
            let choices = SceneChoices()
            choices.conditions = newValue
            objc_setAssociatedObject(self, &conditionsKey, choices, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        }
    }
}

extension UIWindowScene.GeometryPreferences.iOS {
    public var interfaceOrientations: UIInterfaceOrientationMask? {
        get {
            let mask = __interfaceOrientations
            return mask.isEmpty ? nil : mask
        }
        set { __interfaceOrientations = newValue ?? [] }
    }
}

extension UIWindowScene.GeometryPreferences.Mac {
    public var systemFrame: CGRect? {
        get {
            let frame = __systemFrame
            return frame.isNull ? nil : frame
        }
        set { __systemFrame = newValue ?? .null }
    }
}

extension UIWindowScene.ActivationRequestOptions {
    @MainActor @preconcurrency public var placement: (any UIWindowScenePlacement)? {
        get { (objc_getAssociatedObject(self, &placementKey) as? PlacementBox)?.placement }
        set {
            objc_setAssociatedObject(
                self, &placementKey, newValue.map { PlacementBox($0) }, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        }
    }
}

extension UIWindowScene.ActivationConfiguration {
    public convenience init(
        userActivity: NSUserActivity, options: UIWindowScene.ActivationRequestOptions? = nil,
        preview: UITargetedPreview? = nil
    ) {
        self.init(__userActivity: userActivity)
        self.options = options
        self.preview = preview
    }
}

private protocol ActivationActionReplacing {}

extension ActivationActionReplacing {
    init(replacement: Self) { self = replacement }
}

extension UIWindowScene.ActivationAction: ActivationActionReplacing {}

extension UIWindowScene.ActivationAction {
    @MainActor @preconcurrency public convenience init(
        title: String? = nil, subtitle: String? = nil, image: UIImage? = nil,
        identifier: UIAction.Identifier? = nil, discoverabilityTitle: String? = nil,
        attributes: UIMenuElement.Attributes = [], alternate: UIAction? = nil,
        _ configuration: @escaping UIWindowScene.ActivationAction.ConfigurationProvider
    ) {
        let (objectClass, selector, code) = nativeMaker(
            "UIWindowSceneActivationAction", "actionWithIdentifier:alternateAction:configurationProvider:")
        typealias Maker = @convention(c) (
            AnyClass, Selector, NSString?, UIAction?, @escaping UIWindowScene.ActivationAction.ConfigurationProvider
        ) -> Unmanaged<UIWindowScene.ActivationAction>
        let made = unsafeBitCast(code, to: Maker.self)(
            objectClass, selector, identifier?.rawValue as NSString?, alternate, configuration
        ).takeUnretainedValue()
        self.init(replacement: made as! Self)
        if let title { self.title = title }
        self.subtitle = subtitle
        if let image { self.image = image }
        self.discoverabilityTitle = discoverabilityTitle
        self.attributes = attributes
    }
}

/// Passes each frame of a display link to a closure; the link keeps it alive.
private final class FrameReceiver: NSObject {
    let action: @Sendable (CADisplayLink) -> Void

    init(_ action: @escaping @Sendable (CADisplayLink) -> Void) { self.action = action }

    @objc func frame(_ link: CADisplayLink) { action(link) }
}

extension UIWindowScene {
    @MainActor @preconcurrency public func displayLink(
        action: @escaping @Sendable (QuartzCore.CADisplayLink) -> Void
    ) -> QuartzCore.CADisplayLink? {
        screen.displayLink(withTarget: FrameReceiver(action), selector: #selector(FrameReceiver.frame(_:)))
    }
}

extension UIApplication {
    /// A phone without Apple's servers names no app as the default for a role.
    nonisolated public func isDefault(_ category: UIApplication.Category) throws -> Bool { false }
}

extension UIApplication.CategoryDefaultError {
    nonisolated public static let statusLastProvidedDateErrorKey =
        "UIApplicationCategoryDefaultStatusLastProvidedDateErrorKey"
    nonisolated public static let retryAvailableDateErrorKey =
        "UIApplicationCategoryDefaultRetryAvailableDateErrorKey"
}

extension UIFocusSystem {
    /// An iPhone with no keyboard has no focus system.
    @MainActor @preconcurrency public class func focusSystem(
        for environment: any UIFocusEnvironment
    ) -> UIFocusSystem? {
        nil
    }
}
