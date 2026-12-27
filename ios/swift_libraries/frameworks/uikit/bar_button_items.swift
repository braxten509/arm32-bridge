// Bar button items made in one call, their badges, groups and symbol effects.
//
// Used by games that fill navigation bars and toolbars.
// Uses UIKit's Objective-C bar button item and the symbol effect objects.
//
// Main parts, in order: makers, badges, symbol effects, then visibility priorities.

import Foundation
import ObjectiveC
import Symbols

extension UIBarButtonItem {
    @MainActor @preconcurrency public convenience init(
        systemItem: UIBarButtonItem.SystemItem, primaryAction: UIAction? = nil, menu: UIMenu? = nil
    ) {
        self.init(barButtonSystemItem: systemItem, target: nil, action: nil)
        if let primaryAction { self.primaryAction = primaryAction }
        self.menu = menu
    }

    @MainActor @preconcurrency public convenience init(
        title: String? = nil, image: UIImage? = nil, primaryAction: UIAction? = nil, menu: UIMenu? = nil
    ) {
        self.init()
        if let primaryAction { self.primaryAction = primaryAction }
        if let title { self.title = title }
        if let image { self.image = image }
        self.menu = menu
    }

    @MainActor @preconcurrency public convenience init(
        title: String?, image: UIImage?, target: AnyObject?, action: Selector?, menu: UIMenu? = nil
    ) {
        self.init()
        self.title = title
        self.image = image
        self.target = target
        self.action = action
        self.menu = menu
    }
}

private var badgeKey: UInt8 = 0

extension UIBarButtonItem {
    @MainActor public struct Badge: Equatable {
        public var foregroundColor: UIColor?
        public var backgroundColor: UIColor?
        public var font: UIFont?
        private var count: Int?
        private var words: String?

        public static func count(_ count: Int) -> Badge { Badge(count: count) }

        public static func string(_ string: String) -> Badge { Badge(words: string) }

        public static func indicator() -> Badge { Badge() }

        public var stringValue: String? {
            if let count { return count.formatted() }
            return words
        }

        nonisolated public static func == (a: Badge, b: Badge) -> Bool {
            MainActor.assumeIsolated {
                a.count == b.count && a.words == b.words && a.foregroundColor == b.foregroundColor
                    && a.backgroundColor == b.backgroundColor && a.font == b.font
            }
        }

        fileprivate func nativeObject() -> NSObject {
            let object: NSObject
            if let count {
                let (objectClass, selector, code) = nativeMaker("UIBarButtonItemBadge", "badgeWithCount:")
                typealias Call = @convention(c) (AnyClass, Selector, Int) -> Unmanaged<NSObject>
                object = unsafeBitCast(code, to: Call.self)(objectClass, selector, count).takeUnretainedValue()
            } else if let words {
                let (objectClass, selector, code) = nativeMaker("UIBarButtonItemBadge", "badgeWithString:")
                typealias Call = @convention(c) (AnyClass, Selector, NSString) -> Unmanaged<NSObject>
                object = unsafeBitCast(code, to: Call.self)(objectClass, selector, words as NSString)
                    .takeUnretainedValue()
            } else {
                object = callMaker("UIBarButtonItemBadge", "indicatorBadge")
            }
            setIfTaken(object, "foregroundColor", foregroundColor)
            setIfTaken(object, "backgroundColor", backgroundColor)
            setIfTaken(object, "font", font)
            return object
        }
    }

    @MainActor @preconcurrency public var badge: Badge? {
        get { associatedValue(self, &badgeKey) }
        set {
            associate(newValue, with: self, &badgeKey)
            setIfTaken(self, "badge", newValue?.nativeObject())
        }
    }
}

private typealias EffectCall = @convention(c) (AnyObject, Selector, NSObject, NSObject, Bool) -> Void

extension UIBarButtonItem {
    private func sendEffect(_ name: String, _ effect: NSObject, _ options: SymbolEffectOptions, _ animated: Bool) {
        let selector = NSSelectorFromString(name)
        guard responds(to: selector), let code = method(for: selector) else { return }
        unsafeBitCast(code, to: EffectCall.self)(self, selector, effect, barSymbolOptions(options), animated)
    }

    @MainActor @preconcurrency public func addSymbolEffect(
        _ effect: some SymbolEffect & DiscreteSymbolEffect, options: SymbolEffectOptions = .default,
        animated: Bool = true
    ) {
        sendEffect("addSymbolEffect:options:animated:", barSymbolEffect(effect), options, animated)
    }

    @MainActor @preconcurrency public func addSymbolEffect(
        _ effect: some SymbolEffect & IndefiniteSymbolEffect, options: SymbolEffectOptions = .default,
        animated: Bool = true
    ) {
        sendEffect("addSymbolEffect:options:animated:", barSymbolEffect(effect), options, animated)
    }

    @MainActor @preconcurrency public func addSymbolEffect(
        _ effect: some SymbolEffect & DiscreteSymbolEffect & IndefiniteSymbolEffect,
        options: SymbolEffectOptions = .default, animated: Bool = true
    ) {
        sendEffect("addSymbolEffect:options:animated:", barSymbolEffect(effect), options, animated)
    }

    @MainActor @preconcurrency public func removeSymbolEffect(
        ofType effect: some SymbolEffect & DiscreteSymbolEffect, options: SymbolEffectOptions = .default,
        animated: Bool = true
    ) {
        sendEffect("removeSymbolEffectOfType:options:animated:", barSymbolEffect(effect), options, animated)
    }

    @MainActor @preconcurrency public func removeSymbolEffect(
        ofType effect: some SymbolEffect & IndefiniteSymbolEffect, options: SymbolEffectOptions = .default,
        animated: Bool = true
    ) {
        sendEffect("removeSymbolEffectOfType:options:animated:", barSymbolEffect(effect), options, animated)
    }

    @MainActor @preconcurrency public func removeSymbolEffect(
        ofType effect: some SymbolEffect & DiscreteSymbolEffect & IndefiniteSymbolEffect,
        options: SymbolEffectOptions = .default, animated: Bool = true
    ) {
        sendEffect("removeSymbolEffectOfType:options:animated:", barSymbolEffect(effect), options, animated)
    }

    @MainActor @preconcurrency public func removeAllSymbolEffects(
        options: SymbolEffectOptions = .default, animated: Bool = true
    ) {
        let selector = NSSelectorFromString("removeAllSymbolEffectsWithOptions:animated:")
        guard responds(to: selector), let code = method(for: selector) else { return }
        typealias Call = @convention(c) (AnyObject, Selector, NSObject, Bool) -> Void
        unsafeBitCast(code, to: Call.self)(self, selector, barSymbolOptions(options), animated)
    }

    @MainActor @preconcurrency public func setSymbolImage(
        _ image: UIImage, contentTransition: some SymbolEffect & ContentTransitionSymbolEffect,
        options: SymbolEffectOptions = .default
    ) {
        let selector = NSSelectorFromString("setSymbolImage:withContentTransition:options:")
        guard responds(to: selector), let code = method(for: selector) else {
            self.image = image
            return
        }
        typealias Call = @convention(c) (AnyObject, Selector, UIImage, NSObject, NSObject) -> Void
        unsafeBitCast(code, to: Call.self)(
            self, selector, image, barSymbolEffect(contentTransition), barSymbolOptions(options))
    }
}

extension UIBarButtonItemVisibilityPriority {
    public init(lowerThan other: UIBarButtonItemVisibilityPriority) {
        self.init(rawValue: other.rawValue - 1)
    }

    public init(higherThan other: UIBarButtonItemVisibilityPriority) {
        self.init(rawValue: other.rawValue + 1)
    }
}

extension UIBarButtonItemVisibilityPriority: Comparable {
    public static func < (
        lhs: borrowing UIBarButtonItemVisibilityPriority, rhs: borrowing UIBarButtonItemVisibilityPriority
    ) -> Bool {
        lhs.rawValue < rhs.rawValue
    }
}
