// Names individual horizontal and vertical directions and sets of them.
//
// Used by views that move or select in a direction.
// Uses raw values for directions and bit flags for sets.
//
// Main parts, in order: horizontal and vertical directions.

@frozen public enum HorizontalDirection: Int8, CaseIterable, Codable {
    case leading
    case trailing

    @frozen public struct Set: OptionSet {
        public let rawValue: Int8
        public init(rawValue: Int8) { self.rawValue = rawValue }
        public init(_ direction: HorizontalDirection) { self = direction == .leading ? .leading : .trailing }

        public static let leading = Self(rawValue: 1)
        public static let trailing = Self(rawValue: 2)
        public static let all: Self = [.leading, .trailing]
    }
}

@frozen public enum VerticalDirection: Int8, CaseIterable, Codable {
    case up
    case down

    @frozen public struct Set: OptionSet {
        public let rawValue: Int8
        public init(rawValue: Int8) { self.rawValue = rawValue }
        public init(_ direction: VerticalDirection) { self = direction == .up ? .up : .down }

        public static let up = Self(rawValue: 1)
        public static let down = Self(rawValue: 2)
        public static let all: Self = [.up, .down]
    }
}
