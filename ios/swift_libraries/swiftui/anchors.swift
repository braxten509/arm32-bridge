// Points and rectangles of one view, told to another that sees them from its own corner.
//
// Used by programs together with preferences. Uses `Spot`, which knows where a view lies.
//
// Main parts, in order: `Anchor`, `Anchor.Source` with the usual ones, and the modifiers that tell of them.

import CoreGraphics

/// A value of some view's, for any other view: given where that one lies, as it sees the value.
@usableFromInline
package class AnchorValueBoxBase<Value> {
    func value(from spot: Spot?) -> Value { fatalError("an anchor without a value") }
}

/// What to take from a view, once that view has a place.
@usableFromInline
package class AnchorBoxBase<Value> {
    func anchor(_ spot: Spot) -> AnchorValueBoxBase<Value> { fatalError("a source without a value") }
}

private final class AnchorValue<Value>: AnchorValueBoxBase<Value> {
    private let see: (Spot?) -> Value
    init(_ see: @escaping (Spot?) -> Value) { self.see = see }
    override func value(from spot: Spot?) -> Value { return see(spot) }
}

private final class AnchorSource<Value>: AnchorBoxBase<Value> {
    private let make: (Spot) -> AnchorValueBoxBase<Value>
    init(_ make: @escaping (Spot) -> AnchorValueBoxBase<Value>) { self.make = make }
    override func anchor(_ spot: Spot) -> AnchorValueBoxBase<Value> { return make(spot) }
}

@frozen
public struct Anchor<Value> {
    fileprivate let box: AnchorValueBoxBase<Value>

    fileprivate init(_ box: AnchorValueBoxBase<Value>) { self.box = box }

    /// The value as `spot` sees it, or as the whole screen does.
    func value(from spot: Spot?) -> Value { return box.value(from: spot) }

    @frozen
    public struct Source {
        private var box: AnchorBoxBase<Value>

        fileprivate init(_ make: @escaping (Spot) -> AnchorValueBoxBase<Value>) { box = AnchorSource(make) }

        func anchor(_ spot: Spot) -> Anchor<Value> { return Anchor(box.anchor(spot)) }
    }
}

extension Anchor: @unchecked Sendable where Value: Sendable {}
extension Anchor.Source: @unchecked Sendable where Value: Sendable {}

extension Anchor: Equatable where Value: Equatable {
    public static func == (first: Anchor<Value>, second: Anchor<Value>) -> Bool {
        return first.box === second.box || first.value(from: nil) == second.value(from: nil)
    }
}

extension Anchor: Hashable where Value: Hashable {
    public func hash(into hasher: inout Hasher) { value(from: nil).hash(into: &hasher) }
}

extension Anchor.Source {
    public init<Part>(_ array: [Anchor<Part>.Source]) where Value == [Part] {
        self.init { spot in
            let anchors = array.map { $0.anchor(spot) }
            return AnchorValue { viewer in anchors.map { $0.value(from: viewer) } }
        }
    }
    public init<Part>(_ anchor: Anchor<Part>.Source?) where Value == Part? {
        self.init { spot in
            let anchor = anchor?.anchor(spot)
            return AnchorValue { viewer in anchor?.value(from: viewer) }
        }
    }
}

extension Anchor.Source where Value == CGRect {
    private static func rectangle(_ part: @escaping (CGSize) -> CGRect) -> Anchor<Value>.Source {
        return .init { spot in
            AnchorValue { viewer in
                let own = part(spot.rectangle.size)
                let onScreen = spot.onScreen(own)
                return viewer?.inside(onScreen) ?? onScreen
            }
        }
    }
    public static func rect(_ rectangle: CGRect) -> Anchor<Value>.Source { return .rectangle { _ in rectangle } }
    public static var bounds: Anchor<CGRect>.Source { return .rectangle { CGRect(origin: .zero, size: $0) } }
}

extension Anchor.Source where Value == CGPoint {
    private static func point(_ part: @escaping (CGSize) -> CGPoint) -> Anchor<Value>.Source {
        return .init { spot in
            AnchorValue { viewer in
                let onScreen = spot.onScreen(CGRect(origin: part(spot.rectangle.size), size: .zero))
                return (viewer?.inside(onScreen) ?? onScreen).origin
            }
        }
    }
    public static func point(_ point: CGPoint) -> Anchor<Value>.Source { return .point { _ in point } }
    public static func unitPoint(_ point: UnitPoint) -> Anchor<Value>.Source {
        return .point { point.point(in: CGRect(origin: .zero, size: $0)) }
    }
    public static var topLeading: Anchor<CGPoint>.Source { return .unitPoint(.topLeading) }
    public static var top: Anchor<CGPoint>.Source { return .unitPoint(.top) }
    public static var topTrailing: Anchor<CGPoint>.Source { return .unitPoint(.topTrailing) }
    public static var leading: Anchor<CGPoint>.Source { return .unitPoint(.leading) }
    public static var center: Anchor<CGPoint>.Source { return .unitPoint(.center) }
    public static var trailing: Anchor<CGPoint>.Source { return .unitPoint(.trailing) }
    public static var bottomLeading: Anchor<CGPoint>.Source { return .unitPoint(.bottomLeading) }
    public static var bottom: Anchor<CGPoint>.Source { return .unitPoint(.bottom) }
    public static var bottomTrailing: Anchor<CGPoint>.Source { return .unitPoint(.bottomTrailing) }
}

@frozen
nonisolated public struct _AnchorWritingModifier<AnchorValue, Key: PreferenceKey>: ViewModifier {
    public var anchor: Anchor<AnchorValue>.Source
    public var transform: (Anchor<AnchorValue>) -> Key.Value
    public typealias Body = Never
    @inlinable
    nonisolated public init(
        anchor: Anchor<AnchorValue>.Source, transform: @escaping (Anchor<AnchorValue>) -> Key.Value
    ) {
        self.anchor = anchor
        self.transform = transform
    }

    public static func _makeView(
        modifier: _GraphValue<_AnchorWritingModifier<AnchorValue, Key>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (outputs, spot) = spotted(body(_Graph(), inputs), inputs)
        let value = Kept(value: modifier.value.transform(modifier.value.anchor.anchor(spot)))
        return outputs.telling(Key.self) { _ in [value] }
    }
}

@frozen
nonisolated public struct _AnchorTransformModifier<AnchorValue, Key: PreferenceKey>: ViewModifier {
    public var anchor: Anchor<AnchorValue>.Source
    public var transform: (inout Key.Value, Anchor<AnchorValue>) -> Void
    public typealias Body = Never
    @inlinable
    nonisolated public init(
        anchor: Anchor<AnchorValue>.Source, transform: @escaping (inout Key.Value, Anchor<AnchorValue>) -> Void
    ) {
        self.anchor = anchor
        self.transform = transform
    }

    public static func _makeView(
        modifier: _GraphValue<_AnchorTransformModifier<AnchorValue, Key>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (outputs, spot) = spotted(body(_Graph(), inputs), inputs)
        let (anchor, transform) = (modifier.value.anchor.anchor(spot), modifier.value.transform)
        return outputs.telling(Key.self) {
            var whole = Key.whole($0)
            transform(&whole, anchor)
            return [Kept(value: whole)]
        }
    }
}

extension View {
    @inlinable
    nonisolated public func anchorPreference<AnchorValue, Key: PreferenceKey>(
        key: Key.Type = Key.self, value: Anchor<AnchorValue>.Source,
        transform: @escaping (Anchor<AnchorValue>) -> Key.Value
    ) -> some View { return modifier(_AnchorWritingModifier<AnchorValue, Key>(anchor: value, transform: transform)) }
    @inlinable
    nonisolated public func transformAnchorPreference<AnchorValue, Key: PreferenceKey>(
        key: Key.Type = Key.self, value: Anchor<AnchorValue>.Source,
        transform: @escaping (inout Key.Value, Anchor<AnchorValue>) -> Void
    ) -> some View { return modifier(_AnchorTransformModifier<AnchorValue, Key>(anchor: value, transform: transform)) }
}
