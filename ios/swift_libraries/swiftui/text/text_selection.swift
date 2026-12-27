// Holds string selections and enables copying text from a view.
//
// Used by Text and controls that carry a selection.
// Uses string index ranges and the shared environment.
//
// Main parts, in order: selection values, selectability, and view modifiers.

public enum TextSelectionAffinity: Equatable, Hashable {
    case automatic, upstream, downstream
}

public struct TextSelection: Equatable, Hashable {
    public enum Indices: Equatable, Hashable {
        case selection(Range<String.Index>)
        case multiSelection(RangeSet<String.Index>)
    }

    public var indices: Indices
    public private(set) var affinity = TextSelectionAffinity.automatic

    public init(range: Range<String.Index>) { indices = .selection(range) }
    public init(ranges: RangeSet<String.Index>) { indices = .multiSelection(ranges) }
    public init(insertionPoint: String.Index) { self.init(range: insertionPoint..<insertionPoint) }

    public var isInsertion: Bool {
        if case let .selection(range) = indices { return range.isEmpty }
        return false
    }
}

public protocol TextSelectability {
    static var allowsSelection: Bool { get }
}

public struct EnabledTextSelectability: TextSelectability {
    public static let allowsSelection = true
    @usableFromInline internal init() {}
}

public struct DisabledTextSelectability: TextSelectability {
    public static let allowsSelection = false
    @usableFromInline internal init() {}
}

extension TextSelectability where Self == EnabledTextSelectability {
    @export(implementation) public static var enabled: Self { Self() }
}
extension TextSelectability where Self == DisabledTextSelectability {
    @export(implementation) public static var disabled: Self { Self() }
}

private struct TextSelectabilityKey: EnvironmentKey { static let defaultValue = false }
private struct TextAffinityKey: EnvironmentKey { static let defaultValue = TextSelectionAffinity.automatic }

extension EnvironmentValues {
    var allowsTextSelection: Bool {
        get { self[TextSelectabilityKey.self] }
        set { self[TextSelectabilityKey.self] = newValue }
    }
    public var textSelectionAffinity: TextSelectionAffinity {
        get { self[TextAffinityKey.self] }
        set { self[TextAffinityKey.self] = newValue }
    }
}

extension View {
    nonisolated public func textSelection<Selection: TextSelectability>(_ selectability: Selection) -> some View {
        environment(\.allowsTextSelection, Selection.allowsSelection)
    }
    nonisolated public func textSelectionAffinity(_ affinity: TextSelectionAffinity) -> some View {
        environment(\.textSelectionAffinity, affinity)
    }
}
