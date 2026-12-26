// A SceneKit scene as a SwiftUI view.
//
// Used by programs that import both. Apple keeps it in a library of its own, `_SceneKit_SwiftUI`,
// and so do we. Uses our `SwiftUI` and SceneKit's own view.
//
// Main parts, in order: `SceneView`, its options, and the UIKit view inside it.

import Foundation
import SceneKit
import SwiftUI
import UIKit

@preconcurrency
@MainActor
public struct SceneView: View {
    public struct Options: OptionSet {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static let allowsCameraControl = Options(rawValue: 1)
        public static let rendersContinuously = Options(rawValue: 2)
        public static let autoenablesDefaultLighting = Options(rawValue: 4)
        public static let jitteringEnabled = Options(rawValue: 8)
        public static let temporalAntialiasingEnabled = Options(rawValue: 16)
    }

    fileprivate let scene: SCNScene?
    fileprivate let pointOfView: SCNNode?
    fileprivate let options: Options
    fileprivate let preferredFramesPerSecond: Int
    fileprivate let antialiasingMode: SCNAntialiasingMode
    fileprivate let delegate: SCNSceneRendererDelegate?
    fileprivate let technique: SCNTechnique?

    public init(
        scene: SCNScene? = nil, pointOfView: SCNNode? = nil, options: Options = [],
        preferredFramesPerSecond: Int = 60, antialiasingMode: SCNAntialiasingMode = .multisampling4X,
        delegate: (any SCNSceneRendererDelegate)? = nil, technique: SCNTechnique? = nil
    ) {
        self.scene = scene
        self.pointOfView = pointOfView
        self.options = options
        self.preferredFramesPerSecond = preferredFramesPerSecond
        self.antialiasingMode = antialiasingMode
        self.delegate = delegate
        self.technique = technique
    }

    public var body: some View { return SceneHolder(given: self) }
}

private struct SceneHolder: UIViewRepresentable {
    let given: SceneView

    func makeUIView(context: Context) -> SCNView { return SCNView(frame: UIScreen.main.bounds) }

    func updateUIView(_ view: SCNView, context: Context) {
        if view.scene !== given.scene { view.scene = given.scene }
        if view.pointOfView !== given.pointOfView, given.pointOfView != nil { view.pointOfView = given.pointOfView }
        view.allowsCameraControl = given.options.contains(.allowsCameraControl)
        view.rendersContinuously = given.options.contains(.rendersContinuously)
        view.autoenablesDefaultLighting = given.options.contains(.autoenablesDefaultLighting)
        view.isJitteringEnabled = given.options.contains(.jitteringEnabled)
        view.isTemporalAntialiasingEnabled = given.options.contains(.temporalAntialiasingEnabled)
        view.preferredFramesPerSecond = given.preferredFramesPerSecond
        view.antialiasingMode = given.antialiasingMode
        view.delegate = given.delegate
        view.technique = given.technique
    }
}
