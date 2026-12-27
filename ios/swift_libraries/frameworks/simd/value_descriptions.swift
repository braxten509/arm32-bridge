// Hashes quaternion values.
//
// Used by quaternion dictionaries and sets.
// Uses Swift hashers.
//
// Main parts, in order: float and double quaternion hashes.

extension simd_quatf: Hashable {
    public func hash(into hasher: inout Hasher) { hasher.combine(vector) }
}

extension simd_quatd: Hashable {
    public func hash(into hasher: inout Hasher) { hasher.combine(vector) }
}
