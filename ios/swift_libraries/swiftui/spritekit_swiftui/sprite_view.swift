// A SpriteKit scene as a SwiftUI view.
//
// Used by programs that import both. Apple keeps it in a library of its own, `_SpriteKit_SwiftUI`,
// and so do we. Uses our `SwiftUI` and SpriteKit's own view.
//
// Main parts, in order: `SpriteView`, its options, and the UIKit view inside it.

import Foundation
import SpriteKit
import SwiftUI
import UIKit

@preconcurrency
@MainActor
public struct SpriteView: View {
    public struct Options: OptionSet {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static let allowsTransparency = Options(rawValue: 1)
        public static let ignoresSiblingOrder = Options(rawValue: 2)
        public static let shouldCullNonVisibleNodes = Options(rawValue: 4)
    }

    public struct DebugOptions: OptionSet {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static let showsFPS = DebugOptions(rawValue: 1)
        public static let showsNodeCount = DebugOptions(rawValue: 2)
        public static let showsDrawCount = DebugOptions(rawValue: 4)
        public static let showsQuadCount = DebugOptions(rawValue: 8)
        public static let showsPhysics = DebugOptions(rawValue: 16)
        public static let showsFields = DebugOptions(rawValue: 32)
    }

    fileprivate let scene: SKScene
    fileprivate let transition: SKTransition?
    fileprivate let isPaused: Bool
    fileprivate let preferredFramesPerSecond: Int
    fileprivate let options: Options
    fileprivate let debugOptions: DebugOptions
    fileprivate let shouldRender: (TimeInterval) -> Bool

    nonisolated public init(
        scene: SKScene, transition: SKTransition? = nil, isPaused: Bool = false, preferredFramesPerSecond: Int = 60
    ) {
        self.init(
            scene: scene, transition: transition, isPaused: isPaused,
            preferredFramesPerSecond: preferredFramesPerSecond, options: [.shouldCullNonVisibleNodes])
    }

    @preconcurrency
    nonisolated public init(
        scene: SKScene, transition: SKTransition? = nil, isPaused: Bool = false, preferredFramesPerSecond: Int = 60,
        options: Options = [.shouldCullNonVisibleNodes],
        shouldRender: @escaping @MainActor (TimeInterval) -> Bool = { _ in true }
    ) {
        self.init(
            scene: scene, transition: transition, isPaused: isPaused,
            preferredFramesPerSecond: preferredFramesPerSecond, options: options, debugOptions: [],
            shouldRender: shouldRender)
    }

    @preconcurrency
    nonisolated public init(
        scene: SKScene, transition: SKTransition? = nil, isPaused: Bool = false, preferredFramesPerSecond: Int = 60,
        options: Options = [.shouldCullNonVisibleNodes], debugOptions: DebugOptions,
        shouldRender: @escaping @MainActor (TimeInterval) -> Bool = { _ in true }
    ) {
        self.scene = scene
        self.transition = transition
        self.isPaused = isPaused
        self.preferredFramesPerSecond = preferredFramesPerSecond
        self.options = options
        self.debugOptions = debugOptions
        self.shouldRender = unsafeBitCast(shouldRender, to: ((TimeInterval) -> Bool).self)
    }

    public var body: some View { return SceneHolder(sprites: self) }
}

private struct SceneHolder: UIViewRepresentable {
    let sprites: SpriteView

    final class Asked: NSObject, SKViewDelegate {
        var shouldRender: (TimeInterval) -> Bool = { _ in true }
        func view(_ view: SKView, shouldRenderAtTime time: TimeInterval) -> Bool { return shouldRender(time) }
    }

    func makeCoordinator() -> Asked { return Asked() }

    func makeUIView(context: Context) -> SKView {
        let view = SKView(frame: UIScreen.main.bounds)
        view.delegate = context.coordinator
        return view
    }

    func updateUIView(_ view: SKView, context: Context) {
        context.coordinator.shouldRender = sprites.shouldRender
        view.allowsTransparency = sprites.options.contains(.allowsTransparency)
        view.isOpaque = !view.allowsTransparency
        view.ignoresSiblingOrder = sprites.options.contains(.ignoresSiblingOrder)
        view.shouldCullNonVisibleNodes = sprites.options.contains(.shouldCullNonVisibleNodes)
        view.preferredFramesPerSecond = sprites.preferredFramesPerSecond
        view.showsFPS = sprites.debugOptions.contains(.showsFPS)
        view.showsNodeCount = sprites.debugOptions.contains(.showsNodeCount)
        view.showsDrawCount = sprites.debugOptions.contains(.showsDrawCount)
        view.showsQuadCount = sprites.debugOptions.contains(.showsQuadCount)
        view.showsPhysics = sprites.debugOptions.contains(.showsPhysics)
        view.showsFields = sprites.debugOptions.contains(.showsFields)
        if view.scene !== sprites.scene {
            if let transition = sprites.transition, view.scene != nil {
                view.presentScene(sprites.scene, transition: transition)
            } else {
                view.presentScene(sprites.scene)
            }
        }
        view.isPaused = sprites.isPaused
    }

    static func dismantleUIView(_ view: SKView, coordinator: Asked) { view.presentScene(nil) }

    /// All the room there is; without any said, the size of the scene.
    func sizeThatFits(_ proposal: ProposedViewSize, uiView: SKView, context: Context) -> CGSize? {
        return proposal.replacingUnspecifiedDimensions(by: sprites.scene.size)
    }
}
