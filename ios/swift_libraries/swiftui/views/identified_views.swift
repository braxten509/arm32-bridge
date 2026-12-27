// Reports the bounds of views a program identifies.
//
// Used by programs that find hosted views through their identifiers.
// Uses item placement to update the reported rectangle.
//
// Main parts, in order: preference tree, placed bounds, and modifier.

import UIKit

public struct _IdentifiedViewsKey: PreferenceKey {
    public static let defaultValue = _IdentifiedViewTree.empty

    public static func reduce(value: inout _IdentifiedViewTree, nextValue: () -> _IdentifiedViewTree) {
        let next = nextValue()
        switch (value, next) {
        case (_, .empty): break
        case (.empty, _): value = next
        case let (.array(views), _): value = .array(views + [next])
        default: value = .array([value, next])
        }
    }
}

private final class IdentifiedBounds {
    var rectangle = CGRect.zero
    weak var host: PartsView?

    var inWindow: CGRect {
        return onMain { host.map { $0.convert(rectangle, to: nil) } ?? .zero }
    }
}

@frozen
nonisolated public struct _IdentifiedModifier<Identifier: Hashable>: ViewModifier, Equatable {
    public var identifier: Identifier
    public typealias Body = Never

    nonisolated public init(identifier: Identifier) { self.identifier = identifier }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let identifier = AnyHashable(modifier.value.identifier)
        let bounds = IdentifiedBounds()
        let made = body(_Graph(), inputs).changing { item in
            item.placed { whole, look, host, place in
                bounds.host = host
                bounds.rectangle = look.real(whole.rectangle)
                place(whole, look, host)
            }
        }
        let proxy = _IdentifiedViewProxy(identifier: identifier, bounds: { bounds.inWindow })
        let entry = Kept(value: _IdentifiedViewTree.proxy(proxy))
        return made.telling(_IdentifiedViewsKey.self) { [entry] + $0 }
    }
}

extension View {
    @MainActor @preconcurrency
    public func _identified<Identifier: Hashable>(by identifier: Identifier) -> some View {
        return modifier(_IdentifiedModifier(identifier: identifier))
    }
}
