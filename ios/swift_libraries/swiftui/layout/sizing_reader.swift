// Builds content that needs to know how large other views are, in the same layout pass.
//
// Used by our Charts, which divides its room by the sizes of the program's own labels, titles and legend.
// Uses the view tree of nodes.swift and the parts of layout.swift.

import CoreGraphics

/// Shows what `content` makes, giving it a way to ask a view's size before anything is placed.
///
/// A view asked about is built only to be measured; it is never on the screen.
@_spi(GameBridge) nonisolated public struct _SizingReader<Content: View>: View {
    let content: (_ sizeOf: (AnyView, ProposedViewSize) -> CGSize) -> Content

    public init(content: @escaping (_ sizeOf: (AnyView, ProposedViewSize) -> CGSize) -> Content) {
        self.content = content
    }

    public typealias Body = Never
    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            var asked = 0
            let shown = view.value.content { sized, offer in
                return onMain {
                    asked += 1
                    let made = make(sized, AnyHashable("sized \(asked)"), inputs)
                    return layered(made.items(), .center).size(offer)
                }
            }
            return make(shown, "sizing content", inputs)
        }
    }
}
