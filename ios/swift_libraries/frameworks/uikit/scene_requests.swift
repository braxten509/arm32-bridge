// Describes a request to open or reactivate a scene.
//
// Used by applications that open windows from Swift.
// Uses the underlying scene session activation call.
//
// Main parts, in order: activation requests and window placement values.

import Foundation

public struct UISceneSessionActivationRequest: Hashable {
    public let role: UISceneSession.Role
    public let session: UISceneSession?
    public var userActivity: NSUserActivity?
    public var options: UIScene.ActivationRequestOptions?

    public init(
        role: UISceneSession.Role = .windowApplication, userActivity: NSUserActivity? = nil,
        options: UIScene.ActivationRequestOptions? = nil
    ) {
        self.role = role
        session = nil
        self.userActivity = userActivity
        self.options = options
    }

    public init(
        session: UISceneSession, userActivity: NSUserActivity? = nil,
        options: UIScene.ActivationRequestOptions? = nil
    ) {
        role = session.role
        self.session = session
        self.userActivity = userActivity
        self.options = options
    }
}

extension UIApplication {
    @MainActor @preconcurrency public func activateSceneSession(
        for request: UISceneSessionActivationRequest, errorHandler: ((any Error) -> Void)? = nil
    ) {
        if request.session == nil && request.role != .windowApplication {
            errorHandler?(NSError(domain: "UISceneErrorDomain", code: 0))
            return
        }
        requestSceneSessionActivation(
            request.session, userActivity: request.userActivity, options: request.options, errorHandler: errorHandler
        )
    }
}

public protocol UIWindowScenePlacement: Hashable {}

public struct UIWindowSceneStandardPlacement: UIWindowScenePlacement {
    public init() {}
}

public struct UIWindowSceneProminentPlacement: UIWindowScenePlacement {
    public init() {}
}

public struct UIWindowSceneReplacePlacement: UIWindowScenePlacement {
    let sceneSession: UISceneSession

    public init(replacing sceneSession: UISceneSession) {
        self.sceneSession = sceneSession
    }
}

public struct UIWindowScenePushPlacement: UIWindowScenePlacement {
    let sceneSession: UISceneSession

    public init(target sceneSession: UISceneSession) {
        self.sceneSession = sceneSession
    }
}

extension UIWindowScenePlacement where Self == UIWindowSceneStandardPlacement {
    public static func standard() -> Self { Self() }
}

extension UIWindowScenePlacement where Self == UIWindowSceneProminentPlacement {
    public static func prominent() -> Self { Self() }
}

