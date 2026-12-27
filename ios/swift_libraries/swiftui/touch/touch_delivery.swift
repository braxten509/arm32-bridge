// Routes touches to the gesture areas laid out by a view.
//
// Used by PartsView and by controls that need press and cancellation events.
// Uses UIKit touches, the screen clock, and gesture readings.
//
// Main parts, in order: touch areas, active gestures, and touch delivery.

import Foundation
import QuartzCore
import UIKit

struct TouchArea {
    enum Priority { case normal, high, simultaneous }

    let node: Node
    let contains: (CGPoint) -> Bool
    let priority: Priority
    let includesSubviews: Bool
    let begin: () -> ActiveTouch

    init(
        node: Node, contains: @escaping (CGPoint) -> Bool, priority: Priority = .normal,
        includesSubviews: Bool = true, begin: @escaping () -> ActiveTouch
    ) {
        self.node = node
        self.contains = contains
        self.priority = priority
        self.includesSubviews = includesSubviews
        self.begin = begin
    }
}

final class ActiveTouch {
    private let send: (TouchSample) -> Bool
    private let reset: () -> Void
    private(set) var isActive = true

    init(send: @escaping (TouchSample) -> Bool, reset: @escaping () -> Void = {}) {
        self.send = send
        self.reset = reset
    }

    func receive(_ sample: TouchSample) {
        guard isActive else { return }
        if !send(sample) { stop() }
    }

    func stop() {
        guard isActive else { return }
        isActive = false
        reset()
    }

    static func press(
        down: @escaping () -> Void, up: @escaping () -> Void, cancel: @escaping () -> Void,
        tolerance: CGFloat = 10
    ) -> ActiveTouch {
        var start: CGPoint?
        var pressed = false
        return ActiveTouch(
            send: { sample in
                if sample.phase == .began {
                    start = sample.position
                    pressed = true
                    down()
                }
                guard let start, touchDistance(start, sample.position) <= tolerance, sample.phase != .cancelled else {
                    return false
                }
                if sample.phase == .ended {
                    pressed = false
                    up()
                    return false
                }
                return true
            },
            reset: {
                if pressed { cancel() }
            })
    }
}

final class TouchDelivery {
    private var touches: [UITouch] = []
    private var active: [ActiveTouch] = []
    private var last: TouchSample?
    private weak var updates: Updates?

    func update(_ incoming: Set<UITouch>, phase: TouchSample.Phase, event: UIEvent?, in host: PartsView) {
        let firstContact = touches.isEmpty
        if phase == .began {
            touches.append(contentsOf: incoming.filter { touch in !touches.contains { $0 === touch } })
        }
        guard let first = touches.first else { return }
        var point = first.location(in: host)
        var separation: CGVector?
        if touches.count >= 2 {
            let second = touches[1].location(in: host)
            separation = CGVector(dx: second.x - point.x, dy: second.y - point.y)
            point = CGPoint(x: (point.x + second.x) / 2, y: (point.y + second.y) / 2)
        }
        let kind: GestureInputKinds
        switch first.type.rawValue {
        case 1: kind = .indirectTouch
        case 2: kind = .pencil
        case 3: kind = .pointer
        default: kind = .directTouch
        }
        let modifiers = EventModifiers(rawValue: Int(event?.modifierFlags.rawValue ?? 0))
        var sample = TouchSample(
            phase: phase, position: point, time: Date().timeIntervalSinceReferenceDate,
            tapCount: first.tapCount, kind: kind, modifiers: modifiers, separation: separation)
        sample.contacts = touches.map { touch in
            let contactPhase: SpatialEventCollection.Event.Phase
            switch touch.phase {
            case .ended: contactPhase = .ended
            case .cancelled: contactPhase = .cancelled
            default: contactPhase = .active
            }
            let kind: SpatialEventCollection.Event.Kind
            switch touch.type.rawValue {
            case 2: kind = .pencil
            case 3: kind = .pointer
            default: kind = .touch
            }
            var pose: SpatialEventCollection.Event.InputDevicePose?
            if kind == .pencil {
                pose = .init(altitude: .radians(Double(touch.altitudeAngle)),
                             azimuth: .radians(Double(touch.azimuthAngle(in: host))))
            }
            return .init(id: .init(number: ObjectIdentifier(touch)), timestamp: touch.timestamp,
                         kind: kind, location: touch.location(in: host), phase: contactPhase,
                         modifierKeys: modifiers, inputDevicePose: pose)
        }
        if firstContact && phase == .began {
            let areas = host.touchAreas.reversed().filter { !$0.node.isGone && $0.contains(point) }
            let high = areas.first { $0.priority == .high }
            let normal = areas.first { $0.priority == .normal }
            if let area = high ?? normal {
                active.append(area.begin())
            }
            active.append(contentsOf: areas.filter { $0.priority == .simultaneous }.map { $0.begin() })
            if let updates = areas.first?.node.updates, !active.isEmpty {
                self.updates = updates
                updates.touchFrame = { [weak self] in self?.tick() }
                updates.keepMoving()
                updates.arrangeSoon()
            }
        } else if phase == .began {
            sample.phase = .moved
        }
        last = sample
        active.forEach { $0.receive(sample) }
        if phase == .ended || phase == .cancelled {
            touches.removeAll { touch in incoming.contains { $0 === touch } }
            if touches.isEmpty { cancel() }
        }
    }

    private func tick() {
        guard var sample = last, active.contains(where: { $0.isActive }) else { return }
        sample.phase = .clock
        sample.time = Date().timeIntervalSinceReferenceDate
        active.forEach { $0.receive(sample) }
        if active.contains(where: { $0.isActive }) { updates?.keepMoving() }
    }

    func cancel() {
        active.forEach { $0.stop() }
        active = []
        last = nil
        touches = []
    }
}
