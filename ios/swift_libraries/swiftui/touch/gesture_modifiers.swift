// Places a gesture's touch area around a view.
//
// Used by the gesture modifiers and by controls that share touch handling.
// Uses layout placement, coordinate spaces, and touch delivery.
//
// Main parts, in order: options, placement, and view modifiers.

import CoreGraphics
import QuartzCore

@frozen public struct GestureMask: OptionSet {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }
    public static let none = Self(rawValue: 0)
    public static let gesture = Self(rawValue: 1)
    public static let subviews = Self(rawValue: 2)
    public static let all: Self = [.gesture, .subviews]
}

public struct GestureInputKinds: OptionSet {
    public let rawValue: Int8
    public init(rawValue: Int8) { self.rawValue = rawValue }
    public static let directTouch = Self(rawValue: 1)
    public static let indirectTouch = Self(rawValue: 2)
    public static let pencil = Self(rawValue: 4)
    public static let pointer = Self(rawValue: 8)
    public static let all: Self = [.directTouch, .indirectTouch, .pencil, .pointer]
}

public struct ContentShapeKinds: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let interaction = Self(rawValue: 1)
    public static let dragPreview = Self(rawValue: 2)
    public static let contextMenuPreview = Self(rawValue: 4)
    public static let hoverEffect = Self(rawValue: 8)
    public static let accessibility = Self(rawValue: 16)
    public static let focusEffect = Self(rawValue: 32)
    @usableFromInline static let windowDragPreventionUnderTitlebar = Self(rawValue: 64)
}

@frozen
nonisolated public struct _AllowsHitTestingModifier: ViewModifier, Equatable {
    public var allowsHitTesting: Bool
    public typealias Body = Never

    nonisolated public init(allowsHitTesting: Bool) { self.allowsHitTesting = allowsHitTesting }

    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(_Graph(), inputs).changing { item in
            item.looking { look, _ in look.isTouchable = look.isTouchable && modifier.value.allowsHitTesting }
        }
    }
}

private struct GestureModifier<Kind: Gesture>: ViewModifier {
    let gesture: Kind
    let mask: GestureMask
    let priority: TouchArea.Priority
    let enabled: Bool
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let configuration = modifier.value
        return body(_Graph(), inputs).changing { item in
            item.placed { place, look, host, put in
                let first = host.touchAreas.count
                put(place, look, host)
                guard look.isTouchable, look.opacity > 0, inputs.environment.isEnabled, configuration.enabled else {
                    return
                }
                if !configuration.mask.contains(.subviews), host.touchAreas.count > first {
                    host.touchAreas.removeSubrange(first...)
                }
                guard configuration.mask.contains(.gesture) else { return }
                let rect = look.real(place.rectangle)
                let spot = Spot(inputs.around.spaces)
                spot.note(place.rectangle, look, host)
                let coordinate: (CGPoint, CoordinateSpace) -> CGPoint = { [weak host] point, space in
                    let world = host?.convert(point, to: nil) ?? point
                    let location = CGRect(origin: world, size: .zero)
                    switch space {
                    case .global: return world
                    case .local: return spot.inside(location).origin
                    case let .named(name): return spot.spaces[name]?.inside(location).origin ?? world
                    }
                }
                host.touchAreas.append(
                    TouchArea(
                        node: inputs.node,
                        contains: { [weak host] point in
                            let world = host?.convert(point, to: nil) ?? point
                            let local = spot.inside(CGRect(origin: world, size: .zero)).origin
                            let bounds = CGRect(origin: .zero, size: rect.size)
                            return look.touchShape?(local, bounds)
                                ?? (bounds.left..<bounds.right ~= local.x && bounds.top..<bounds.bottom ~= local.y)
                        }, priority: configuration.priority, includesSubviews: configuration.mask.contains(.subviews)
                    ) {
                        let gestureInputs = _GestureInputs(
                            location: coordinate,
                            anchor: { point in
                                let local = coordinate(point, .local)
                                let size = rect.size
                                return UnitPoint(
                                    x: size.width == 0 ? 0 : local.x / size.width,
                                    y: size.height == 0 ? 0 : local.y / size.height)
                            }, node: inputs.node)
                        let output = Kind._makeGesture(
                            gesture: _GraphValue(configuration.gesture), inputs: gestureInputs)
                        return ActiveTouch(
                            send: { sample in
                                switch output.receive(sample) {
                                case .waiting, .changed: return true
                                case .ended, .failed: return false
                                }
                            }, reset: output.reset)
                    })
            }
        }
    }
}

extension View {
    nonisolated public func allowsHitTesting(_ enabled: Bool) -> some View {
        return modifier(_AllowsHitTestingModifier(allowsHitTesting: enabled))
    }

    nonisolated public func gesture<T: Gesture>(_ gesture: T, including mask: GestureMask = .all) -> some View {
        return modifier(GestureModifier(gesture: gesture, mask: mask, priority: .normal, enabled: true))
    }

    nonisolated public func gesture<T: Gesture>(_ gesture: T, name: String, isEnabled: Bool = true) -> some View {
        return modifier(GestureModifier(gesture: gesture, mask: .all, priority: .normal, enabled: isEnabled))
    }

    nonisolated public func highPriorityGesture<T: Gesture>(
        _ gesture: T, including mask: GestureMask = .all
    ) -> some View {
        return modifier(GestureModifier(gesture: gesture, mask: mask, priority: .high, enabled: true))
    }

    nonisolated public func highPriorityGesture<T: Gesture>(
        _ gesture: T, name: String, isEnabled: Bool = true
    ) -> some View {
        return modifier(GestureModifier(gesture: gesture, mask: .all, priority: .high, enabled: isEnabled))
    }

    nonisolated public func simultaneousGesture<T: Gesture>(
        _ gesture: T, including mask: GestureMask = .all
    ) -> some View {
        return modifier(GestureModifier(gesture: gesture, mask: mask, priority: .simultaneous, enabled: true))
    }

    nonisolated public func simultaneousGesture<T: Gesture>(
        _ gesture: T, name: String, isEnabled: Bool = true
    ) -> some View {
        return modifier(GestureModifier(gesture: gesture, mask: .all, priority: .simultaneous, enabled: isEnabled))
    }

    nonisolated public func onTapGesture(count: Int = 1, perform action: @escaping () -> Void) -> some View {
        return gesture(TapGesture(count: count).onEnded { action() })
    }

    @_disfavoredOverload
    nonisolated public func onTapGesture(
        count: Int = 1, coordinateSpace: CoordinateSpace = .local, perform action: @escaping (CGPoint) -> Void
    ) -> some View {
        return gesture(
            SpatialTapGesture(count: count, coordinateSpace: coordinateSpace).onEnded { action($0.location) })
    }

    nonisolated public func onTapGesture(
        count: Int = 1, coordinateSpace: some CoordinateSpaceProtocol = .local,
        perform action: @escaping (CGPoint) -> Void
    ) -> some View {
        return onTapGesture(count: count, coordinateSpace: coordinateSpace.coordinateSpace, perform: action)
    }

    nonisolated public func onLongPressGesture(
        minimumDuration: Double = 0.5, maximumDistance: CGFloat = 10,
        perform action: @escaping () -> Void, onPressingChanged: ((Bool) -> Void)? = nil
    ) -> some View {
        return gesture(
            ReportedPress(
                base: LongPressGesture(
                    minimumDuration: minimumDuration,
                    maximumDistance: maximumDistance),
                action: action, pressing: onPressingChanged))
    }

    nonisolated public func onLongPressGesture(
        minimumDuration: Double = 0.5, perform action: @escaping () -> Void, onPressingChanged: ((Bool) -> Void)? = nil
    ) -> some View {
        return onLongPressGesture(
            minimumDuration: minimumDuration, maximumDistance: 10,
            perform: action, onPressingChanged: onPressingChanged)
    }
}

private nonisolated struct ReportedPress: Gesture {
    let base: LongPressGesture
    let action: () -> Void
    let pressing: ((Bool) -> Void)?
    typealias Body = Never

    static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Bool> {
        let view = gesture.value
        let output = LongPressGesture._makeGesture(gesture: _GraphValue(view.base), inputs: inputs)
        var pressed = false
        return _GestureOutputs(
            receive: { sample in
                if sample.phase == .began {
                    pressed = true
                    view.pressing?(true)
                }
                let reading = output.receive(sample)
                if case .ended = reading {
                    pressed = false
                    view.pressing?(false)
                    view.action()
                }
                return reading
            },
            reset: {
                if pressed { view.pressing?(false) }
                output.reset()
            })
    }
}

nonisolated public struct _ModifiersGesture<Content: Gesture>: Gesture {
    let content: Content
    let modifiers: EventModifiers
    public typealias Value = Content.Value
    public typealias Body = Never

    public static func _makeGesture(gesture: _GraphValue<Self>, inputs: _GestureInputs) -> _GestureOutputs<Value> {
        let value = gesture.value
        let output = Content._makeGesture(gesture: _GraphValue(value.content), inputs: inputs)
        return _GestureOutputs(
            receive: { sample in
                guard sample.modifiers.intersection(.all) == value.modifiers else { return .failed }
                return output.receive(sample)
            }, reset: output.reset)
    }
}

extension Gesture {
    public func modifiers(_ modifiers: EventModifiers) -> _ModifiersGesture<Self> {
        return _ModifiersGesture(content: self, modifiers: modifiers)
    }
}

extension View {
    nonisolated public func onTapGesture(
        count: Int = 1, coordinateSpace: some CoordinateSpaceProtocol = .local, inputKinds: GestureInputKinds = .all,
        perform action: @escaping (CGPoint) -> Void
    ) -> some View {
        return gesture(
            SpatialTapGesture(count: count, coordinateSpace: coordinateSpace, inputKinds: inputKinds)
                .onEnded { action($0.location) })
    }

    nonisolated public func onLongPressGesture(
        minimumDuration: Double = 0.5, maximumDistance: CGFloat = 10, inputKinds: GestureInputKinds = .all,
        perform action: @escaping () -> Void, onPressingChanged: ((Bool) -> Void)? = nil
    ) -> some View {
        let base = LongPressGesture(
            minimumDuration: minimumDuration, maximumDistance: maximumDistance,
            inputKinds: inputKinds)
        return gesture(ReportedPress(base: base, action: action, pressing: onPressingChanged))
    }
}
