// Stores window placement and level requests in the scene tree.
//
// Used by apps that share scene declarations across devices.
// Uses scene environment settings and the types used for layout.
//
// Main parts, in order: window level, placement, and scene settings.

import CoreGraphics

public struct WindowLevel: Hashable, Sendable {
    private let level: Int
    public static var automatic: Self { return Self(level: 0) }
    public static var desktop: Self { return Self(level: 1) }
    public static var floating: Self { return Self(level: 2) }
    public static var normal: Self { return Self(level: 3) }
}

public struct WindowProxy {
    public let id: String?
    public let phase: ScenePhase
}

public struct WindowPlacement: Equatable {
    public struct Position: Equatable {
        let direction: Int
        let window: String?

        public static var utilityPanel: Self { return Self(direction: 0, window: nil) }
        public static func leading(_ relativeWindow: WindowProxy) -> Self {
            return Self(direction: 1, window: relativeWindow.id)
        }
        public static func trailing(_ relativeWindow: WindowProxy) -> Self {
            return Self(direction: 2, window: relativeWindow.id)
        }
        public static func above(_ relativeWindow: WindowProxy) -> Self {
            return Self(direction: 3, window: relativeWindow.id)
        }
        public static func below(_ relativeWindow: WindowProxy) -> Self {
            return Self(direction: 4, window: relativeWindow.id)
        }
        public static func replacing(_ relativeWindow: WindowProxy) -> Self {
            return Self(direction: 5, window: relativeWindow.id)
        }
    }

    private var x: CGFloat?
    private var y: CGFloat?
    private var width: CGFloat?
    private var height: CGFloat?
    private var depth: CGFloat?
    private var unit: UnitPoint?
    private var relative: Position?

    public init(_ position: CGPoint? = nil, size: CGSize? = nil) {
        self.init(x: position?.x, y: position?.y, width: size?.width, height: size?.height)
    }

    public init(x: CGFloat? = nil, y: CGFloat? = nil, width: CGFloat? = nil, height: CGFloat? = nil) {
        (self.x, self.y, self.width, self.height) = (x, y, width, height)
    }

    public init(_ position: UnitPoint, size: CGSize? = nil) {
        self.init(position, width: size?.width, height: size?.height)
    }

    public init(_ position: UnitPoint, width: CGFloat? = nil, height: CGFloat? = nil) {
        self.init(x: nil, y: nil, width: width, height: height)
        unit = position
    }

    public init(_ position: Position? = nil) { self.init(position, width: nil) }

    public init(_ position: Position? = nil, size: CGSize? = nil) {
        self.init(position, width: size?.width, height: size?.height)
    }

    public init(_ position: Position? = nil, width: CGFloat? = nil, height: CGFloat? = nil, depth: CGFloat? = nil) {
        self.init(x: nil, y: nil, width: width, height: height)
        relative = position
        self.depth = depth
    }
}

private struct WindowLevelSetting: EnvironmentKey { static let defaultValue = WindowLevel.automatic }

extension Scene {
    nonisolated public func windowLevel(_ level: WindowLevel) -> some Scene {
        return modifier(_EnvironmentKeyWritingModifier(keyPath: \.[setting: SettingKind<WindowLevelSetting>()],
                                                       value: level))
    }
}
