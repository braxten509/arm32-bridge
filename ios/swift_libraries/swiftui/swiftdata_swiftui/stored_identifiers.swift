// `@AppStorage` and `@SceneStorage` for a model's identifier.
//
// Used by programs' views that remember which model was chosen.
// Uses the hooks of SwiftUI's saved values and the identifier's own coding.
//
// Main parts, in order: reading and writing an identifier, app storage, then scene storage.

import Foundation
import SwiftData
import SwiftUI

private func readIdentifier(_ store: UserDefaults, _ key: String) -> PersistentIdentifier? {
    store.data(forKey: key).flatMap { try? JSONDecoder().decode(PersistentIdentifier.self, from: $0) }
}

private func writeIdentifier(_ store: UserDefaults, _ key: String, _ identifier: PersistentIdentifier?) {
    guard let identifier, let data = try? JSONEncoder().encode(identifier) else {
        store.removeObject(forKey: key)
        return
    }
    store.set(data, forKey: key)
}

extension AppStorage {
    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil) where Value == PersistentIdentifier {
        self.init(
            _keeping: wrappedValue, key, store: store,
            decode: { readIdentifier($0, $1) }, encode: { writeIdentifier($0, $1, $2) })
    }

    public init(_ key: String, store: UserDefaults? = nil) where Value == PersistentIdentifier? {
        self.init(
            _keeping: nil, key, store: store,
            decode: { store, key in readIdentifier(store, key).map { $0 as PersistentIdentifier? } },
            encode: { writeIdentifier($0, $1, $2) })
    }
}

extension SceneStorage {
    public init(wrappedValue: Value, _ key: String) where Value == PersistentIdentifier {
        self.init(
            _keeping: wrappedValue, key,
            decode: { readIdentifier($0, $1) }, encode: { writeIdentifier($0, $1, $2) })
    }

    public init(_ key: String) where Value == PersistentIdentifier? {
        self.init(
            _keeping: nil, key,
            decode: { store, key in readIdentifier(store, key).map { $0 as PersistentIdentifier? } },
            encode: { writeIdentifier($0, $1, $2) })
    }
}
