// Delivers supported Pencil actions to the view that registered for them.
//
// Used by the Pencil modifiers.
// Uses UIKit Pencil interactions and converts positions into view coordinates.
//
// Main parts, in order: hover pose, action values, and view modifiers.

import UIKit

public struct PencilHoverPose: Hashable {
    public let location: CGPoint
    public let anchor: UnitPoint
    public let zDistance: CGFloat
    public let altitude: Angle
    public let azimuth: Angle
    public let roll: Angle

    public func hash(into hasher: inout Hasher) {
        hasher.combine(location.x)
        hasher.combine(location.y)
        hasher.combine(anchor)
        hasher.combine(zDistance)
        hasher.combine(altitude)
        hasher.combine(azimuth)
        hasher.combine(roll)
    }
}

public struct PencilDoubleTapGestureValue: Hashable { public let hoverPose: PencilHoverPose? }
public struct PencilSqueezeGestureValue: Hashable { public let hoverPose: PencilHoverPose? }

@frozen public enum PencilSqueezeGesturePhase: Equatable {
    case active(PencilSqueezeGestureValue)
    case ended(PencilSqueezeGestureValue)
    case failed
}

private final class PencilConnection: NSObject, UIPencilInteractionDelegate {
    var tapped: ((PencilDoubleTapGestureValue) -> Void)?
    var squeezed: ((PencilSqueezeGesturePhase) -> Void)?
    weak var view: UIView?
    lazy var interaction = UIPencilInteraction(delegate: self)

    func pencilInteractionDidTap(_ interaction: UIPencilInteraction) {
        tapped?(.init(hoverPose: nil))
    }

    func pencilInteraction(_ interaction: UIPencilInteraction, didReceiveTap tap: UIPencilInteraction.Tap) {
        tapped?(.init(hoverPose: pose(tap.hoverPose)))
    }

    func pencilInteraction(_ interaction: UIPencilInteraction, didReceiveSqueeze squeeze: UIPencilInteraction.Squeeze) {
        let value = PencilSqueezeGestureValue(hoverPose: pose(squeeze.hoverPose))
        switch squeeze.phase {
        case .began, .changed: squeezed?(.active(value))
        case .ended: squeezed?(.ended(value))
        case .cancelled: squeezed?(.failed)
        @unknown default: squeezed?(.failed)
        }
    }

    private func pose(_ pose: UIPencilHoverPose?) -> PencilHoverPose? {
        guard let view, let pose else { return nil }
        let location = view.convert(pose.location, from: view.window)
        let width = view.bounds.size.width
        let height = view.bounds.size.height
        return PencilHoverPose(
            location: location,
            anchor: UnitPoint(x: width > 0 ? location.x / width : 0, y: height > 0 ? location.y / height : 0),
            zDistance: pose.zOffset, altitude: .radians(Double(pose.altitudeAngle)),
            azimuth: .radians(Double(pose.azimuthAngle)), roll: .radians(Double(pose.rollAngle)))
    }
}

private struct PencilModifier: ViewModifier {
    var tapped: ((PencilDoubleTapGestureValue) -> Void)?
    var squeezed: ((PencilSqueezeGesturePhase) -> Void)?
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let content = body(_Graph(), inputs)
        guard NSClassFromString("UIPencilInteraction") != nil else { return content }
        return onMain {
            let node = inputs.node
            let connection = node.kept["pencil connection"] as? PencilConnection ?? PencilConnection()
            node.kept["pencil connection"] = connection
            connection.tapped = modifier.value.tapped
            connection.squeezed = modifier.value.squeezed
            return content.changing { item in
                grouped(item, inputs, "pencil group") { view in
                    if connection.view !== view {
                        connection.view = view
                        view.addInteraction(connection.interaction)
                    }
                }
            }
        }
    }
}

extension View {
    nonisolated public func onPencilDoubleTap(perform action: @escaping (PencilDoubleTapGestureValue) -> Void)
        -> some View
    {
        return modifier(PencilModifier(tapped: action))
    }

    nonisolated public func onPencilSqueeze(perform action: @escaping (PencilSqueezeGesturePhase) -> Void)
        -> some View
    {
        return modifier(PencilModifier(squeezed: action))
    }
}

public enum DigitalCrownRotationalSensitivity: Hashable, Sendable { case low, medium, high }

public struct DigitalCrownEvent: Sendable {
    public var offset: Double
    public var velocity: Double
}

extension View {
    // A phone has no crown and therefore never sends a rotation or an idle event.
    nonisolated public func digitalCrownRotation<Value: BinaryFloatingPoint>(
        _ binding: Binding<Value>, onChange: @escaping (DigitalCrownEvent) -> Void = { _ in },
        onIdle: @escaping () -> Void = {}
    ) -> some View {
        return self
    }

    nonisolated public func digitalCrownRotation<Value: BinaryFloatingPoint>(
        _ binding: Binding<Value>, from minValue: Value, through maxValue: Value,
        sensitivity: DigitalCrownRotationalSensitivity = .high, isContinuous: Bool = false,
        isHapticFeedbackEnabled: Bool = true, onChange: @escaping (DigitalCrownEvent) -> Void = { _ in },
        onIdle: @escaping () -> Void = {}
    ) -> some View {
        return self
    }

    nonisolated public func digitalCrownAccessory<Content: View>(
        @ViewBuilder content: @escaping () -> Content
    ) -> some View {
        return self
    }

    nonisolated public func digitalCrownAccessory(_ visibility: Visibility) -> some View { return self }
}


public struct PencilPreferredAction: Hashable {
    let code: Int

    public static let ignore = Self(code: 0)
    public static let switchEraser = Self(code: 1)
    public static let switchPrevious = Self(code: 2)
    public static let showColorPalette = Self(code: 3)
    public static let showInkAttributes = Self(code: 4)
    public static let showContextualPalette = Self(code: 5)
    public static let runSystemShortcut = Self(code: 6)

    init(code: Int) { self.code = (0...6).contains(code) ? code : 0 }

    public static func == (a: PencilPreferredAction, b: PencilPreferredAction) -> Bool { return a.code == b.code }
    public func hash(into hasher: inout Hasher) { hasher.combine(code) }
    public var hashValue: Int { return hashed(self) }
}

extension EnvironmentValues {
    public var preferredPencilDoubleTapAction: PencilPreferredAction {
        return onMain { PencilPreferredAction(code: UIPencilInteraction.preferredTapAction.rawValue) }
    }

    public var preferredPencilSqueezeAction: PencilPreferredAction {
        return onMain { PencilPreferredAction(code: UIPencilInteraction.preferredSqueezeAction.rawValue) }
    }
}

public struct HandGestureShortcut: Sendable, Equatable {
    public static let primaryAction = Self()

    public static func == (a: HandGestureShortcut, b: HandGestureShortcut) -> Bool { return true }
}

public struct ScrollGestureAxisLock: Hashable, Sendable {
    private let mode: Int
    public static var automatic: Self { return Self(mode: 0) }
    public static var directional: Self { return Self(mode: 1) }
    public static var disabled: Self { return Self(mode: 2) }

    public static func == (a: ScrollGestureAxisLock, b: ScrollGestureAxisLock) -> Bool { return a.mode == b.mode }
    public func hash(into hasher: inout Hasher) { hasher.combine(mode) }
    public var hashValue: Int { return hashed(self) }
}

struct ScrollGestureAxisLockSetting: EnvironmentKey {
    static let defaultValue = ScrollGestureAxisLock.automatic
}

extension View {
    nonisolated public func handGestureShortcut(_ shortcut: HandGestureShortcut, isEnabled: Bool = true) -> some View {
        return self
    }

    @MainActor @preconcurrency
    public func scrollGestureAxisLock(_ lock: ScrollGestureAxisLock) -> some View {
        return environment(\.[setting: SettingKind<ScrollGestureAxisLockSetting>()], lock)
    }
}
