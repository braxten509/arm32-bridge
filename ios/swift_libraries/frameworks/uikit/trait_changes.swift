// Tells views when traits they care about change, and lets them choose traits for what is inside them.
//
// Used by views, view controllers, presentation controllers, and window scenes.
// Uses values kept with each object, and calls of the Objective-C side that spread chosen traits.
//
// Main parts, in order: a registration, the kept list, the protocol, and each class that follows it.

import Foundation
import ObjectiveC

@MainActor public protocol UITraitChangeObservable {
    typealias TraitChangeHandler<TraitEnvironment> =
        (_ traitEnvironment: TraitEnvironment, _ previousTraitCollection: UITraitCollection) -> Void
    where TraitEnvironment: UITraitEnvironment

    @discardableResult
    func registerForTraitChanges<TraitEnvironment>(
        _ traits: [UITrait], handler: @escaping Self.TraitChangeHandler<TraitEnvironment>
    ) -> any UITraitChangeRegistration where TraitEnvironment: UITraitEnvironment

    @discardableResult
    func registerForTraitChanges(_ traits: [UITrait], target: Any, action: Selector) -> any UITraitChangeRegistration

    @discardableResult
    func registerForTraitChanges(_ traits: [UITrait], action: Selector) -> any UITraitChangeRegistration

    func unregisterForTraitChanges(_ registration: any UITraitChangeRegistration)
}

private final class TraitRegistration: NSObject, UITraitChangeRegistration {
    let traits: Set<ObjectIdentifier>
    let report: @MainActor (NSObject, UITraitCollection) -> Void

    init(traits: [UITrait], report: @escaping @MainActor (NSObject, UITraitCollection) -> Void) {
        self.traits = Set(traits.map { ObjectIdentifier($0) })
        self.report = report
    }

    func copy(with zone: NSZone? = nil) -> Any { self }
}

private final class TraitWatch {
    var registrations: [TraitRegistration] = []
    var overrides = UITraitOverrides()
}

private var traitWatchKey: UInt8 = 0

private func traitWatch(of object: NSObject) -> TraitWatch {
    if let watch = objc_getAssociatedObject(object, &traitWatchKey) as? TraitWatch { return watch }
    let watch = TraitWatch()
    objc_setAssociatedObject(object, &traitWatchKey, watch, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
    return watch
}

@MainActor private func register(
    _ traits: [UITrait], on object: NSObject, report: @escaping @MainActor (NSObject, UITraitCollection) -> Void
) -> any UITraitChangeRegistration {
    let registration = TraitRegistration(traits: traits, report: report)
    traitWatch(of: object).registrations.append(registration)
    return registration
}

@MainActor private func register(
    _ traits: [UITrait], on object: NSObject, target: AnyObject?, action: Selector
) -> any UITraitChangeRegistration {
    register(traits, on: object) { [weak target] changed, previous in
        _ = (target as? NSObject)?.perform(action, with: changed, with: previous)
    }
}

private func unregister(_ registration: any UITraitChangeRegistration, from object: NSObject) {
    traitWatch(of: object).registrations.removeAll { $0 === (registration as AnyObject) }
}

@MainActor private func reportTraitChanges(
    of object: NSObject, to current: UITraitCollection, from previous: UITraitCollection?
) {
    guard let watch = objc_getAssociatedObject(object, &traitWatchKey) as? TraitWatch else { return }
    guard !watch.registrations.isEmpty, let previous else { return }
    let changed = Set(current.changedTraits(from: previous).map { ObjectIdentifier($0) })
    for registration in watch.registrations where !registration.traits.isDisjoint(with: changed) {
        registration.report(object, previous)
    }
}

/// Keeps the chosen traits and hands them to the Objective-C side, which spreads them downwards.
@MainActor private func choose(_ overrides: UITraitOverrides, on object: NSObject) {
    traitWatch(of: object).overrides = overrides
    let selector = Selector(("_setTraitOverrideCollection:"))
    if object.responds(to: selector) {
        let collection = overrides.allEntries.isEmpty ? nil : UITraitCollection(base: nil, overrides: overrides)
        _ = object.perform(selector, with: collection)
    }
}

extension UIView: UITraitChangeObservable {
    @discardableResult public func registerForTraitChanges<Environment>(
        _ traits: [UITrait], handler: @escaping UIView.TraitChangeHandler<Environment>
    ) -> any UITraitChangeRegistration where Environment: UITraitEnvironment {
        register(traits, on: self) { object, previous in
            if let environment = object as? Environment { handler(environment, previous) }
        }
    }

    @discardableResult public func registerForTraitChanges(
        _ traits: [UITrait], target: Any, action: Selector
    ) -> any UITraitChangeRegistration {
        register(traits, on: self, target: target as AnyObject, action: action)
    }

    @discardableResult public func registerForTraitChanges(
        _ traits: [UITrait], action: Selector
    ) -> any UITraitChangeRegistration {
        register(traits, on: self, target: self, action: action)
    }

    public func unregisterForTraitChanges(_ registration: any UITraitChangeRegistration) {
        unregister(registration, from: self)
    }

    public var traitOverrides: UITraitOverrides {
        get { traitWatch(of: self).overrides }
        set { choose(newValue, on: self) }
    }

    @objc(_traitsDidChangeFromCollection:) func traitsChanged(from previous: UITraitCollection?) {
        reportTraitChanges(of: self, to: traitCollection, from: previous)
    }
}

extension UIViewController: UITraitChangeObservable {
    @discardableResult public func registerForTraitChanges<Environment>(
        _ traits: [UITrait], handler: @escaping UIViewController.TraitChangeHandler<Environment>
    ) -> any UITraitChangeRegistration where Environment: UITraitEnvironment {
        register(traits, on: self) { object, previous in
            if let environment = object as? Environment { handler(environment, previous) }
        }
    }

    @discardableResult public func registerForTraitChanges(
        _ traits: [UITrait], target: Any, action: Selector
    ) -> any UITraitChangeRegistration {
        register(traits, on: self, target: target as AnyObject, action: action)
    }

    @discardableResult public func registerForTraitChanges(
        _ traits: [UITrait], action: Selector
    ) -> any UITraitChangeRegistration {
        register(traits, on: self, target: self, action: action)
    }

    public func unregisterForTraitChanges(_ registration: any UITraitChangeRegistration) {
        unregister(registration, from: self)
    }

    public var traitOverrides: UITraitOverrides {
        get { traitWatch(of: self).overrides }
        set { choose(newValue, on: self) }
    }

    @objc(_traitsDidChangeFromCollection:) func traitsChanged(from previous: UITraitCollection?) {
        reportTraitChanges(of: self, to: traitCollection, from: previous)
    }
}

extension UIPresentationController: UITraitChangeObservable {
    @discardableResult public func registerForTraitChanges<Environment>(
        _ traits: [UITrait], handler: @escaping UIPresentationController.TraitChangeHandler<Environment>
    ) -> any UITraitChangeRegistration where Environment: UITraitEnvironment {
        register(traits, on: self) { object, previous in
            if let environment = object as? Environment { handler(environment, previous) }
        }
    }

    @discardableResult public func registerForTraitChanges(
        _ traits: [UITrait], target: Any, action: Selector
    ) -> any UITraitChangeRegistration {
        register(traits, on: self, target: target as AnyObject, action: action)
    }

    @discardableResult public func registerForTraitChanges(
        _ traits: [UITrait], action: Selector
    ) -> any UITraitChangeRegistration {
        register(traits, on: self, target: self, action: action)
    }

    public func unregisterForTraitChanges(_ registration: any UITraitChangeRegistration) {
        unregister(registration, from: self)
    }

    public var traitOverrides: UITraitOverrides {
        get { traitWatch(of: self).overrides }
        set { choose(newValue, on: self) }
    }

    @objc(_traitsDidChangeFromCollection:) func traitsChanged(from previous: UITraitCollection?) {
        reportTraitChanges(of: self, to: traitCollection, from: previous)
    }
}

extension UIWindowScene: UITraitChangeObservable {
    @discardableResult public func registerForTraitChanges<Environment>(
        _ traits: [UITrait], handler: @escaping UIWindowScene.TraitChangeHandler<Environment>
    ) -> any UITraitChangeRegistration where Environment: UITraitEnvironment {
        register(traits, on: self) { object, previous in
            if let environment = object as? Environment { handler(environment, previous) }
        }
    }

    @discardableResult public func registerForTraitChanges(
        _ traits: [UITrait], target: Any, action: Selector
    ) -> any UITraitChangeRegistration {
        register(traits, on: self, target: target as AnyObject, action: action)
    }

    @discardableResult public func registerForTraitChanges(
        _ traits: [UITrait], action: Selector
    ) -> any UITraitChangeRegistration {
        register(traits, on: self, target: self, action: action)
    }

    public func unregisterForTraitChanges(_ registration: any UITraitChangeRegistration) {
        unregister(registration, from: self)
    }

    public var traitOverrides: UITraitOverrides {
        get { traitWatch(of: self).overrides }
        set { choose(newValue, on: self) }
    }

    @objc(_traitsDidChangeFromCollection:) func traitsChanged(from previous: UITraitCollection?) {
        reportTraitChanges(of: self, to: traitCollection, from: previous)
    }
}
