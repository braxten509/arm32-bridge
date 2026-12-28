// Intents that move one of the app's UIKit scenes to what they are about.
//
// Used by UIKit apps whose buttons and widgets perform such intents.
// Uses the scenes of UIKit. Performing one tells the front scene's delegate, then the intent navigates.
//
// Main parts, in order: what the scene's delegate hears, the intent, then its default ways of performing.

import AppIntents
import UIKit

/// A scene delegate that hears of an intent before it navigates.
public protocol AppIntentSceneDelegate: UISceneDelegate {
    func scene(_ scene: UIScene, willPerformAppIntent appIntent: any UISceneAppIntent)
}

extension UIScene.ConnectionOptions {
    /// The intent a scene was opened for. No intent opens a scene on this phone.
    public var appIntent: (any UISceneAppIntent)? { nil }
}

public protocol UISceneAppIntent: TargetContentProvidingIntent {
    func performNavigation(forScene scene: UIScene)
}

/// The scene the person is using, or else any scene the app has.
@MainActor private func frontScene() -> UIScene? {
    let scenes = UIApplication.shared.connectedScenes
    return scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
}

@MainActor private func navigate(_ intent: some UISceneAppIntent) {
    guard let scene = frontScene() else { return }
    (scene.delegate as? any AppIntentSceneDelegate)?.scene(scene, willPerformAppIntent: intent)
    intent.performNavigation(forScene: scene)
}

private func identity(of entity: some AppEntity) -> String { entity.id.entityIdentifierString }

extension UISceneAppIntent {
    public var uiScene: UIScene? {
        guard Thread.isMainThread else { return nil }
        return MainActor.assumeIsolated { frontScene() }
    }

    public func performNavigation(forScene scene: UIScene) {}

    public func perform() async throws -> some IntentResult {
        await navigate(self)
        return .result()
    }
}

extension UISceneAppIntent where Self: OpenIntent {
    /// Names the kind of intent and the thing it opens, so scenes showing the same thing match.
    public var contentIdentifier: String {
        let opened = (target as? any AppEntity).map { identity(of: $0) } ?? String(describing: target)
        return "\(Self.persistentIdentifier):\(opened)"
    }

    public func perform() async throws -> some IntentResult {
        await navigate(self)
        return .result()
    }
}
