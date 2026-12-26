// Connects UIKit controls to SwiftUI actions and editing callbacks.
//
// Used by switches, sliders, steppers, and text entry.
// Uses UIKit target actions and transactions.
//
// Main parts, in order: control events and derived bindings.

import UIKit

@MainActor
final class ControlEvents: NSObject {
    var change: (UIControl) -> Void = { _ in }
    var edit: (Bool) -> Void = { _ in }
    private var editing = false

    @objc private func valueChanged(_ control: UIControl) { change(control) }

    @objc private func began() {
        guard !editing else { return }
        editing = true
        edit(true)
    }

    @objc private func ended() {
        guard editing else { return }
        editing = false
        edit(false)
    }

    static func attach(
        to control: UIControl, in node: Node, for event: UIControl.Event = .valueChanged, tracksTouch: Bool = false
    ) -> ControlEvents {
        if let events = node.kept["control events"] as? ControlEvents { return events }
        let events = ControlEvents()
        node.kept["control events"] = events
        control.addTarget(events, action: #selector(valueChanged(_:)), for: event)
        if tracksTouch {
            control.addTarget(events, action: #selector(began), for: .touchDown)
            control.addTarget(events, action: #selector(ended), for: [.touchUpInside, .touchUpOutside, .touchCancel])
        }
        return events
    }
}

private final class ControlBindingLocation<Value>: AnyLocation<Value> {
    let get: () -> Value
    let set: (Value, Transaction) -> Void

    init(get: @escaping () -> Value, set: @escaping (Value, Transaction) -> Void) {
        (self.get, self.set) = (get, set)
    }

    override func read() -> Value { return get() }

    override func write(_ value: Value, _ transaction: Transaction) {
        transaction.run { set(value, transaction) }
    }
}

func controlBinding<Value>(
    get: @escaping () -> Value, set: @escaping (Value, Transaction) -> Void
) -> Binding<Value> {
    return Binding(location: ControlBindingLocation(get: get, set: set), value: get())
}
