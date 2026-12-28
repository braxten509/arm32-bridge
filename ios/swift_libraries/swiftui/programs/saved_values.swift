// Saves values in the app or in the current window.
//
// Used by views and scenes that keep values between launches.
// Uses UserDefaults and the value locations in properties.swift.
//
// Main parts, in order: the defaults watcher, value locations, wrappers, and typed initializers.

import Dispatch
import Foundation

private final class DefaultsWatcher: NSObject {
    let store: UserDefaults
    let key: String
    let changed: () -> Void
    private var notice: NSObjectProtocol?

    init(_ store: UserDefaults, _ key: String, changed: @escaping () -> Void) {
        self.store = store
        self.key = key
        self.changed = changed
        super.init()
        if !key.contains(".") { store.addObserver(self, forKeyPath: key, options: [.new], context: nil) }
        notice = NotificationCenter.default.addObserver(
            forName: UserDefaults.didChangeNotification, object: nil, queue: .main
        ) { [weak self] _ in self?.changed() }
    }

    deinit {
        if !key.contains(".") { store.removeObserver(self, forKeyPath: key) }
        if let notice { NotificationCenter.default.removeObserver(notice) }
    }

    override func observeValue(
        forKeyPath keyPath: String?, of object: Any?,
        change: [NSKeyValueChangeKey: Any]?, context: UnsafeMutableRawPointer?
    ) {
        if Thread.isMainThread { changed() } else { DispatchQueue.main.async(execute: changed) }
    }
}

@usableFromInline
internal final class UserDefaultLocation<Value>: AnyLocation<Value>, @unchecked Sendable {
    let key: String
    let explicitStore: UserDefaults?
    let store: UserDefaults
    let fallback: Value
    private let decode: (UserDefaults, String) -> Value?
    private let encode: (UserDefaults, String, Value) -> Void
    private let signal: KeptValue<Value>
    private var watcher: DefaultsWatcher?

    @usableFromInline
    var wasRead = false

    init(
        _ key: String, _ fallback: Value, explicitStore: UserDefaults?, store: UserDefaults,
        decode: @escaping (UserDefaults, String) -> Value?,
        encode: @escaping (UserDefaults, String, Value) -> Void
    ) {
        self.key = key
        self.fallback = fallback
        self.explicitStore = explicitStore
        let resolvedStore = explicitStore ?? store
        self.store = resolvedStore
        self.decode = decode
        self.encode = encode
        signal = KeptValue(decode(resolvedStore, key) ?? fallback)
    }

    func inStore(_ store: UserDefaults) -> UserDefaultLocation<Value> {
        let store = explicitStore ?? store
        if self.store === store { return self }
        return UserDefaultLocation(
            key, fallback, explicitStore: explicitStore, store: store, decode: decode, encode: encode)
    }

    override func watch(_ node: Node) {
        signal.watch(node)
        if watcher == nil {
            watcher = DefaultsWatcher(store, key) { [weak self] in self?.refresh() }
        }
    }

    private func refresh() { signal.write(decode(store, key) ?? fallback, .now) }

    override func read() -> Value {
        wasRead = true
        if let node = Node.current { watch(node) }
        return decode(store, key) ?? fallback
    }

    override func write(_ value: Value, _ transaction: Transaction) {
        transaction.run {
            encode(store, key, value)
            refresh()
        }
    }

    @usableFromInline
    func get() -> Value { return read() }

    @usableFromInline
    func set(_ value: Value, transaction: Transaction) { write(value, transaction) }

    @usableFromInline
    func update() -> (Value, Bool) {
        let value = decode(store, key) ?? fallback
        let changed = !isSame(value, signal.quietly)
        signal.write(value, .now)
        return (value, changed && wasRead)
    }

    @usableFromInline
    static func == (lhs: UserDefaultLocation<Value>, rhs: UserDefaultLocation<Value>) -> Bool {
        return lhs.store === rhs.store && lhs.key == rhs.key
    }
}

private struct AppStoreKey: EnvironmentKey {
    static var defaultValue: UserDefaults { return .standard }
}

private struct SceneStoreKey: EnvironmentKey {
    static let defaultValue: String? = nil
}

extension EnvironmentValues {
    @usableFromInline
    internal var defaultAppStorageDefaults: UserDefaults {
        get { return self[AppStoreKey.self] }
        set { self[AppStoreKey.self] = newValue }
    }

    var savedSceneName: String? {
        get { return self[SceneStoreKey.self] }
        set { self[SceneStoreKey.self] = newValue }
    }
}

extension View {
    nonisolated public func defaultAppStorage(_ store: UserDefaults) -> some View {
        return environment(\.defaultAppStorageDefaults, store)
    }
}

extension Scene {
    nonisolated public func defaultAppStorage(_ store: UserDefaults) -> some Scene {
        return modifier(_EnvironmentKeyWritingModifier(keyPath: \.defaultAppStorageDefaults, value: store))
    }
}

@frozen
@propertyWrapper
public struct AppStorage<Value>: DynamicProperty, ConnectedProperty {
    @usableFromInline
    internal var location: UserDefaultLocation<Value>

    private init(
        _ key: String, value: Value, store: UserDefaults?,
        decode: @escaping (UserDefaults, String) -> Value?,
        encode: @escaping (UserDefaults, String, Value) -> Void
    ) {
        location = UserDefaultLocation(
            key, value, explicitStore: store, store: .standard, decode: decode, encode: encode)
    }

    public var wrappedValue: Value {
        get { return location.read() }
        nonmutating set { location.write(newValue, .now) }
    }

    public var projectedValue: Binding<Value> { return Binding(location: location, value: location.read()) }

    mutating func connect(_ node: Node, _ place: Int) {
        let wanted = location.inStore(node.environment.defaultAppStorageDefaults)
        if location.explicitStore == nil {
            node.settingsRead.append { $0.defaultAppStorageDefaults === wanted.store }
        }
        if let kept = node.kept[place] as? UserDefaultLocation<Value>, kept == wanted {
            location = kept
        } else {
            location = wanted
            node.kept[place] = wanted
        }
    }
}

@usableFromInline
internal class SceneStorageTransformBox {}

private final class SceneValueTransform<Value>: SceneStorageTransformBox {
    let make: (String, Value) -> UserDefaultLocation<Value>

    init(
        _ decode: @escaping (UserDefaults, String) -> Value?,
        _ encode: @escaping (UserDefaults, String, Value) -> Void
    ) {
        make = { key, value in
            UserDefaultLocation(key, value, explicitStore: .standard, store: .standard, decode: decode, encode: encode)
        }
    }
}

extension AppStorage: Sendable where Value: Sendable {}

/// For libraries over SwiftUI that keep kinds of their own, as SwiftData keeps identifiers.
extension AppStorage {
    public init(
        _keeping value: Value, _ key: String, store: UserDefaults?,
        decode: @escaping (UserDefaults, String) -> Value?, encode: @escaping (UserDefaults, String, Value) -> Void
    ) { self.init(key, value: value, store: store, decode: decode, encode: encode) }
}

@frozen
@propertyWrapper
public struct SceneStorage<Value>: DynamicProperty, ConnectedProperty {
    @usableFromInline
    internal var _key: String
    @usableFromInline
    internal var _domain: String?
    @usableFromInline
    internal var _value: Value
    @usableFromInline
    internal var _location: AnyLocation<Value>?
    @usableFromInline
    internal var _transformBox: SceneStorageTransformBox

    private init(
        _ key: String, value: Value,
        decode: @escaping (UserDefaults, String) -> Value?,
        encode: @escaping (UserDefaults, String, Value) -> Void
    ) {
        _key = key
        _value = value
        _transformBox = SceneValueTransform(decode, encode)
    }

    public var wrappedValue: Value {
        get { return _location?.read() ?? _value }
        nonmutating set { _location?.write(newValue, .now) }
    }

    public var projectedValue: Binding<Value> {
        guard let location = _location else { return .constant(_value) }
        return Binding(location: location, value: location.read())
    }

    mutating func connect(_ node: Node, _ place: Int) {
        let domain = node.environment.savedSceneName ?? "main"
        let slot = Data("\(domain.count):\(domain)\(_key)".utf8).base64EncodedString()
        let key = "SwiftUI-SceneStorage-\(slot)"
        node.settingsRead.append { ($0.savedSceneName ?? "main") == domain }
        if let kept = node.kept[place] as? UserDefaultLocation<Value>, kept.key == key {
            _location = kept
        } else if let transform = _transformBox as? SceneValueTransform<Value> {
            let made = transform.make(key, _value)
            node.kept[place] = made
            _location = made
        }
        _domain = domain
    }
}

extension AppStorage {
    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil) where Value == Bool {
        self.init(
            key, value: wrappedValue, store: store,
            decode: { $0.object(forKey: $1) as? Bool }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil) where Value == Data {
        self.init(
            key, value: wrappedValue, store: store,
            decode: { $0.object(forKey: $1) as? Data }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil) where Value == Double {
        self.init(
            key, value: wrappedValue, store: store,
            decode: { $0.object(forKey: $1) as? Double }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil) where Value == Int {
        self.init(
            key, value: wrappedValue, store: store,
            decode: { $0.object(forKey: $1) as? Int }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil) where Value == String {
        self.init(
            key, value: wrappedValue, store: store,
            decode: { $0.object(forKey: $1) as? String }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil) where Value == URL {
        self.init(
            key, value: wrappedValue, store: store,
            decode: { $0.url(forKey: $1) }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil) where Value == Date {
        self.init(
            key, value: wrappedValue, store: store,
            decode: { ($0.object(forKey: $1) as? Double).map { Date(timeIntervalSinceReferenceDate: $0) } },
            encode: { $0.set($2.timeIntervalSinceReferenceDate, forKey: $1) })
    }

    public init(wrappedValue: Value = .automatic, _ key: String, store: UserDefaults? = nil)
    where Value == ToolbarLabelStyle {
        self.init(
            key, value: wrappedValue, store: store,
            decode: { ($0.object(forKey: $1) as? Int).map(ToolbarLabelStyle.init(storageValue:)) },
            encode: { $0.set($2.storageValue, forKey: $1) })
    }

}

extension AppStorage where Value: ExpressibleByNilLiteral {
    public init(_ key: String, store: UserDefaults? = nil) where Value == Bool? {
        self.init(
            key, value: nil, store: store,
            decode: { $0.object(forKey: $1) as? Bool }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String, store: UserDefaults? = nil) where Value == Data? {
        self.init(
            key, value: nil, store: store,
            decode: { $0.object(forKey: $1) as? Data }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String, store: UserDefaults? = nil) where Value == Double? {
        self.init(
            key, value: nil, store: store,
            decode: { $0.object(forKey: $1) as? Double }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String, store: UserDefaults? = nil) where Value == Int? {
        self.init(
            key, value: nil, store: store,
            decode: { $0.object(forKey: $1) as? Int }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String, store: UserDefaults? = nil) where Value == String? {
        self.init(
            key, value: nil, store: store,
            decode: { $0.object(forKey: $1) as? String }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String, store: UserDefaults? = nil) where Value == URL? {
        self.init(
            key, value: nil, store: store,
            decode: { $0.url(forKey: $1) }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String, store: UserDefaults? = nil) where Value == Date? {
        self.init(
            key, value: nil, store: store,
            decode: { ($0.object(forKey: $1) as? Double).map { Date(timeIntervalSinceReferenceDate: $0) } },
            encode: { $0.set($2?.timeIntervalSinceReferenceDate, forKey: $1) })
    }

}

extension AppStorage {
    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil)
    where Value: RawRepresentable, Value.RawValue == Int {
        self.init(
            key, value: wrappedValue, store: store,
            decode: { ($0.object(forKey: $1) as? Int).flatMap(Value.init(rawValue:)) },
            encode: { $0.set($2.rawValue, forKey: $1) })
    }

    public init<Raw>(_ key: String, store: UserDefaults? = nil)
    where Value == Raw?, Raw: RawRepresentable, Raw.RawValue == Int {
        self.init(
            key, value: nil, store: store,
            decode: { ($0.object(forKey: $1) as? Int).flatMap(Raw.init(rawValue:)) },
            encode: { $0.set($2?.rawValue, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil)
    where Value: RawRepresentable, Value.RawValue == String {
        self.init(
            key, value: wrappedValue, store: store,
            decode: { ($0.object(forKey: $1) as? String).flatMap(Value.init(rawValue:)) },
            encode: { $0.set($2.rawValue, forKey: $1) })
    }

    public init<Raw>(_ key: String, store: UserDefaults? = nil)
    where Value == Raw?, Raw: RawRepresentable, Raw.RawValue == String {
        self.init(
            key, value: nil, store: store,
            decode: { ($0.object(forKey: $1) as? String).flatMap(Raw.init(rawValue:)) },
            encode: { $0.set($2?.rawValue, forKey: $1) })
    }

}

extension SceneStorage: @unchecked Sendable where Value: Sendable {}

extension SceneStorage {
    public init(
        _keeping value: Value, _ key: String,
        decode: @escaping (UserDefaults, String) -> Value?, encode: @escaping (UserDefaults, String, Value) -> Void
    ) { self.init(key, value: value, decode: decode, encode: encode) }
}

extension SceneStorage {
    public init(wrappedValue: Value, _ key: String) where Value == Bool {
        self.init(
            key, value: wrappedValue,
            decode: { $0.object(forKey: $1) as? Bool }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String) where Value == Data {
        self.init(
            key, value: wrappedValue,
            decode: { $0.object(forKey: $1) as? Data }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String) where Value == Double {
        self.init(
            key, value: wrappedValue,
            decode: { $0.object(forKey: $1) as? Double }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String) where Value == Int {
        self.init(
            key, value: wrappedValue,
            decode: { $0.object(forKey: $1) as? Int }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String) where Value == String {
        self.init(
            key, value: wrappedValue,
            decode: { $0.object(forKey: $1) as? String }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String) where Value == URL {
        self.init(
            key, value: wrappedValue,
            decode: { $0.url(forKey: $1) }, encode: { $0.set($2, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String) where Value == Date {
        self.init(
            key, value: wrappedValue,
            decode: { ($0.object(forKey: $1) as? Double).map { Date(timeIntervalSinceReferenceDate: $0) } },
            encode: { $0.set($2.timeIntervalSinceReferenceDate, forKey: $1) })
    }

}

extension SceneStorage where Value: ExpressibleByNilLiteral {
    public init(_ key: String) where Value == Bool? {
        self.init(
            key, value: nil,
            decode: { $0.object(forKey: $1) as? Bool }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String) where Value == Data? {
        self.init(
            key, value: nil,
            decode: { $0.object(forKey: $1) as? Data }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String) where Value == Double? {
        self.init(
            key, value: nil,
            decode: { $0.object(forKey: $1) as? Double }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String) where Value == Int? {
        self.init(
            key, value: nil,
            decode: { $0.object(forKey: $1) as? Int }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String) where Value == String? {
        self.init(
            key, value: nil,
            decode: { $0.object(forKey: $1) as? String }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String) where Value == URL? {
        self.init(
            key, value: nil,
            decode: { $0.url(forKey: $1) }, encode: { $0.set($2, forKey: $1) })
    }

    public init(_ key: String) where Value == Date? {
        self.init(
            key, value: nil,
            decode: { ($0.object(forKey: $1) as? Double).map { Date(timeIntervalSinceReferenceDate: $0) } },
            encode: { $0.set($2?.timeIntervalSinceReferenceDate, forKey: $1) })
    }

}

extension SceneStorage {
    public init(wrappedValue: Value, _ key: String)
    where Value: RawRepresentable, Value.RawValue == Int {
        self.init(
            key, value: wrappedValue,
            decode: { ($0.object(forKey: $1) as? Int).flatMap(Value.init(rawValue:)) },
            encode: { $0.set($2.rawValue, forKey: $1) })
    }

    public init<Raw>(_ key: String)
    where Value == Raw?, Raw: RawRepresentable, Raw.RawValue == Int {
        self.init(
            key, value: nil,
            decode: { ($0.object(forKey: $1) as? Int).flatMap(Raw.init(rawValue:)) },
            encode: { $0.set($2?.rawValue, forKey: $1) })
    }

    public init(wrappedValue: Value, _ key: String)
    where Value: RawRepresentable, Value.RawValue == String {
        self.init(
            key, value: wrappedValue,
            decode: { ($0.object(forKey: $1) as? String).flatMap(Value.init(rawValue:)) },
            encode: { $0.set($2.rawValue, forKey: $1) })
    }

    public init<Raw>(_ key: String)
    where Value == Raw?, Raw: RawRepresentable, Raw.RawValue == String {
        self.init(
            key, value: nil,
            decode: { ($0.object(forKey: $1) as? String).flatMap(Raw.init(rawValue:)) },
            encode: { $0.set($2?.rawValue, forKey: $1) })
    }

}


extension AppStorage {
    public init(wrappedValue: Value = TabViewCustomization(), _ key: String, store: UserDefaults? = nil)
    where Value == TabViewCustomization {
        self.init(customization: wrappedValue, key, store: store)
    }

    public init<RowValue: Identifiable>(
        wrappedValue: Value = TableColumnCustomization<RowValue>(), _ key: String, store: UserDefaults? = nil
    ) where Value == TableColumnCustomization<RowValue> {
        self.init(customization: wrappedValue, key, store: store)
    }

    private init(customization: Value, _ key: String, store: UserDefaults?) where Value: Codable {
        self.init(key, value: customization, store: store, decode: decodeCustomization, encode: encodeCustomization)
    }
}

extension SceneStorage {
    public init<RowValue: Identifiable>(
        wrappedValue: Value = TableColumnCustomization<RowValue>(), _ key: String
    ) where Value == TableColumnCustomization<RowValue> {
        self.init(key, value: wrappedValue, decode: decodeCustomization, encode: encodeCustomization)
    }

    public init(wrappedValue: Value = TabViewCustomization(), _ key: String, store: UserDefaults? = nil)
    where Value == TabViewCustomization {
        self.init(key, value: wrappedValue,
                  decode: { decodeCustomization(store ?? $0, $1) },
                  encode: { encodeCustomization(store ?? $0, $1, $2) })
    }
}

private func decodeCustomization<Value: Decodable>(_ store: UserDefaults, _ key: String) -> Value? {
    guard let data = store.data(forKey: key) else { return nil }
    return try? JSONDecoder().decode(Value.self, from: data)
}

private func encodeCustomization<Value: Encodable>(_ store: UserDefaults, _ key: String, _ value: Value) {
    guard let data = try? JSONEncoder().encode(value) else { return }
    store.set(data, forKey: key)
}
