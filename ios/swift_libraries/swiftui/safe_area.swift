// Which views may reach under the parts of the screen that a phone covers.
//
// Used by programs. A game's screen has no such parts here, so these change nothing yet.
//
// Main parts, in order: the older modifier, the newer one, and the calls.

@frozen
nonisolated public struct _SafeAreaIgnoringLayout: ViewModifier {
    public var edges: Edge.Set
    public typealias Body = Never
    @inlinable
    nonisolated public init(edges: Edge.Set = .all) { self.edges = edges }
    public static func _makeView(
        modifier: _GraphValue<_SafeAreaIgnoringLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return body(_Graph(), inputs) }
}

@frozen
nonisolated public struct _SafeAreaRegionsIgnoringLayout: ViewModifier {
    public var regions: SafeAreaRegions
    public var edges: Edge.Set
    public typealias Body = Never
    @inlinable
    nonisolated package init(regions: SafeAreaRegions, edges: Edge.Set) {
        self.regions = regions
        self.edges = edges
    }
    public static func _makeView(
        modifier: _GraphValue<_SafeAreaRegionsIgnoringLayout>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return body(_Graph(), inputs) }
}

extension View {
    @inlinable
    nonisolated public func edgesIgnoringSafeArea(_ edges: Edge.Set) -> some View {
        return modifier(_SafeAreaIgnoringLayout(edges: edges))
    }
    @inlinable
    nonisolated public func ignoresSafeArea(
        _ regions: SafeAreaRegions = .all, edges: Edge.Set = .all
    ) -> some View { return modifier(_SafeAreaRegionsIgnoringLayout(regions: regions, edges: edges)) }
}
