// Carries Swift configuration values to their UIKit objects and keeps what those objects lack.
//
// Used by button and background configurations.
// Uses Objective-C object copying and typed calls for geometry.
//
// Main parts, in order: creating objects, keeping values, geometry, and text attributes.

import Foundation
import ObjectiveC

func makeUIKitObject(_ className: String, factory: String = "new") -> NSObject {
    guard let objectClass = NSClassFromString(className) as? NSObject.Type else {
        preconditionFailure("Missing UIKit class \(className)")
    }
    let selector = NSSelectorFromString(factory)
    guard factory != "new", let method = class_getClassMethod(objectClass, selector) else {
        return objectClass.init()
    }
    typealias Call = @convention(c) (AnyObject, Selector) -> Unmanaged<NSObject>
    let call = unsafeBitCast(method_getImplementation(method), to: Call.self)
    return call(objectClass as AnyObject, selector).takeUnretainedValue()
}

struct NativeConfiguration {
    private(set) var object: NSObject
    // What was set from Swift, so it reads back even where the object keeps no such value.
    private var kept: [String: Any?] = [:]

    init(_ object: NSObject, copy: Bool = false) {
        self.object = copy ? object.copy() as! NSObject : object
    }

    func get<Value>(_ key: String, or fallback: Value) -> Value {
        if let entry = kept[key] { return (entry as? Value) ?? fallback }
        let booleanName = "is" + key.prefix(1).uppercased() + key.dropFirst()
        guard object.responds(to: NSSelectorFromString(key))
            || object.responds(to: NSSelectorFromString(booleanName))
        else { return fallback }
        return object.value(forKey: key) as? Value ?? fallback
    }

    mutating func set(_ value: Any?, for key: String) {
        object = object.copy() as! NSObject
        kept.updateValue(value, forKey: key)
        if object.responds(to: setterSelector(key)) { object.setValue(value, forKey: key) }
    }

    /// Sets a value whose setter takes away another one, as a plain text does with an attributed one.
    mutating func set(_ value: Any?, for key: String, insteadOf other: String) {
        set(value, for: key)
        kept.updateValue(nil, forKey: other)
    }

    /// A copy of one of the objects that hold a part of the values.
    func part(_ key: String) -> NativeConfiguration {
        NativeConfiguration(object.value(forKey: key) as! NSObject, copy: true)
    }

    /// Hands a part over as `change` leaves it.
    mutating func changePart(_ key: String, _ change: (inout NativeConfiguration) -> Void) {
        var changed = part(key)
        change(&changed)
        object = object.copy() as! NSObject
        _ = object.perform(NSSelectorFromString("gamebridgeTakePart:named:"), with: changed.object, with: key)
    }

    /// The same values set from Swift, over another object.
    func showing(_ other: NSObject) -> NativeConfiguration {
        var result = self
        result.object = other.copy() as! NSObject
        return result
    }

    func size(_ key: String, or fallback: CGSize = .zero) -> CGSize {
        if let entry = kept[key] { return (entry as? CGSize) ?? fallback }
        let selector = NSSelectorFromString(key)
        guard object.responds(to: selector), let implementation = object.method(for: selector) else {
            return fallback
        }
        typealias Read = @convention(c) (AnyObject, Selector) -> CGSize
        return unsafeBitCast(implementation, to: Read.self)(object, selector)
    }

    mutating func setSize(_ size: CGSize, for key: String) {
        object = object.copy() as! NSObject
        kept.updateValue(size, forKey: key)
        let selector = setterSelector(key)
        guard object.responds(to: selector), let implementation = object.method(for: selector) else { return }
        typealias Write = @convention(c) (AnyObject, Selector, CGSize) -> Void
        unsafeBitCast(implementation, to: Write.self)(object, selector, size)
    }

    func insets(_ key: String, or fallback: NSDirectionalEdgeInsets = .zero) -> NSDirectionalEdgeInsets {
        if let entry = kept[key] { return (entry as? NSDirectionalEdgeInsets) ?? fallback }
        let selector = NSSelectorFromString(key)
        guard object.responds(to: selector), let implementation = object.method(for: selector) else {
            return fallback
        }
        typealias Read = @convention(c) (AnyObject, Selector) -> NSDirectionalEdgeInsets
        return unsafeBitCast(implementation, to: Read.self)(object, selector)
    }

    mutating func setInsets(_ insets: NSDirectionalEdgeInsets, for key: String) {
        object = object.copy() as! NSObject
        kept.updateValue(insets, forKey: key)
        let selector = setterSelector(key)
        guard object.responds(to: selector), let implementation = object.method(for: selector) else { return }
        typealias Write = @convention(c) (AnyObject, Selector, NSDirectionalEdgeInsets) -> Void
        unsafeBitCast(implementation, to: Write.self)(object, selector, insets)
    }

    mutating func call(_ selectorName: String, forgetting key: String) {
        object = object.copy() as! NSObject
        kept.removeValue(forKey: key)
        let selector = NSSelectorFromString(selectorName)
        if object.responds(to: selector) { _ = object.perform(selector) }
    }

    func updated(_ selectorName: String, with argument: Any) -> NativeConfiguration {
        var result = self
        let selector = NSSelectorFromString(selectorName)
        if object.responds(to: selector),
            let next = object.perform(selector, with: argument)?.takeUnretainedValue() as? NSObject
        {
            result.object = next.copy() as! NSObject
        }
        return result
    }

    func colorTransformer(_ key: String) -> UIConfigurationColorTransformer? {
        if let entry = kept[key] { return (entry as? ColorTransformValue)?.transformer }
        guard let block = get(key, or: nil as NativeColorTransform?) else { return nil }
        return UIConfigurationColorTransformer(block, identity: ObjectIdentifier(block as AnyObject))
    }

    mutating func setColorTransformer(_ transformer: UIConfigurationColorTransformer?, for key: String) {
        let block: NativeColorTransform? = transformer.map { item in { input in item(input) } }
        set(block, for: key)
        kept.updateValue(transformer.map { ColorTransformValue(transformer: $0) }, forKey: key)
    }

    func textTransformer(_ key: String) -> UIConfigurationTextAttributesTransformer? {
        kept[key].flatMap { $0 as? UIConfigurationTextAttributesTransformer }
    }

    mutating func setTextTransformer(_ transformer: UIConfigurationTextAttributesTransformer?, for key: String) {
        let block: NativeTextTransform? = transformer.map { item in
            { input in
                let attributes = input as? [NSAttributedString.Key: Any] ?? [:]
                return nativeDictionary(item(AttributeContainer(attributes))) as NSDictionary
            }
        }
        set(block, for: key)
        kept.updateValue(transformer, forKey: key)
    }
}

private func setterSelector(_ key: String) -> Selector {
    NSSelectorFromString("set" + key.prefix(1).uppercased() + key.dropFirst() + ":")
}

func configurationInsets(_ insets: NSDirectionalEdgeInsets) -> [CGFloat] {
    [insets.top, insets.leading, insets.bottom, insets.trailing]
}

func configurationSize(_ size: CGSize) -> [CGFloat] { [size.width, size.height] }

typealias NativeColorTransform = @convention(block) (UIColor) -> UIColor
private typealias NativeTextTransform = @convention(block) (NSDictionary) -> NSDictionary

private struct ColorTransformValue {
    let transformer: UIConfigurationColorTransformer
}

func nativeDictionary(_ container: AttributeContainer) -> [NSAttributedString.Key: Any] {
    (try? [NSAttributedString.Key: Any](container, including: AttributeScopes.UIKitAttributes.self)) ?? [:]
}

func nativeAttributes(_ string: AttributedString?) -> NSAttributedString? {
    guard let string else { return nil }
    return (try? NSAttributedString(string, including: AttributeScopes.UIKitAttributes.self))
        ?? NSAttributedString(string)
}

func swiftAttributes(_ string: NSAttributedString?) -> AttributedString? {
    guard let string else { return nil }
    return (try? AttributedString(string, including: AttributeScopes.UIKitAttributes.self))
        ?? AttributedString(string)
}
