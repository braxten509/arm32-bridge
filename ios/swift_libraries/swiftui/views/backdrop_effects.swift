// Puts an effect behind a view, made from a stand-in for what lies under it.
//
// Used by programs that change how their backdrop looks.
// Uses the system's thinnest material as the stand-in, since it shows what is underneath.
//
// Main parts, in order: the modifier, the stand-in, and the view method.

@frozen nonisolated public struct _BackdropEffect<Backdrop: View>: ViewModifier {
    @usableFromInline var backdrop: Backdrop
    public typealias Body = Never

    @inlinable nonisolated init(backdrop: Backdrop) { self.backdrop = backdrop }

    public static func _makeView(
        modifier: _GraphValue<_BackdropEffect<Backdrop>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let backdrop = modifier.value.backdrop
        return changedByOwn(inputs, body) { content, inputs in
            make(PlaceholderContentView<_BackdropEffect<Backdrop>>(content: content).background(backdrop), 0, inputs)
        }
    }
}

@frozen nonisolated public struct _BackdropEffectPlaceholder: View {
    @inlinable nonisolated init() {}
    public typealias Body = Never

    public static func _makeView(
        view: _GraphValue<_BackdropEffectPlaceholder>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return onMain { make(Rectangle().fill(Material.ultraThin), 0, inputs) }
    }
}

extension View {
    nonisolated public func _backdropEffect<Effect: View>(
        _ transform: (_BackdropEffectPlaceholder) -> Effect
    ) -> some View {
        return modifier(_BackdropEffect(backdrop: transform(_BackdropEffectPlaceholder())))
    }
}
