# Our own SwiftUI

SwiftUI is Apple's newest screen toolkit. New games start through it, and some draw their menus with it.
This folder is our own version, written from what programs see of it (names, types and what an iPhone shows),
never from Apple's code. It is built on a Mac by [`build_layers.sh`](../build_layers.sh) into `libswiftSwiftUI.dylib`.

## What must match

- **Names.** Programs look up the compiler's own names (`$s7SwiftUI4ViewP…`). So types, calls, generic
  parameters' order, labels and whether something is `nonisolated`, `@MainActor` or `mutating` must be the same.
- **Fields.** `@frozen` types lie inside the program itself: the same stored fields, types and order.
- **Inlined code.** What is `@inlinable` or `@export(implementation)` on an iPhone is a copy inside the program.
  It calls helpers that are `@usableFromInline`; those must exist too, though no document names them.
- **What is shown**, and the order in which a program is told of things.

## How it works

Each file says in its first line what it is for. File names are used once only, in all folders together.

| Folder | What is in it | Where to begin |
| --- | --- | --- |
| `views/` | The tree of made views, what each keeps, carrying out changes once a turn, settings, lists of views, UIKit's views | `nodes.swift`, `updates.swift`, `views.swift`, `parts_view.swift` |
| `layout/` | Sizes and places: stacks, frames, grids, lines to align with, the parts a phone covers | `layout.swift`, `layout_protocol.swift` |
| `scrolling/` | Scrolled views, and long lists that only make the rows that are seen | `scrolled_area.swift`, `lazy_lines.swift` |
| `movement/` | Animations, transitions, keyframes, and what turns, stretches or shifts a view | `movements.swift`, `transitions.swift` |
| `drawing/` | Colors, outlines, gradients, canvases and effects | `shape_styles.swift`, `shapes.swift` |
| `text/` | Texts, fonts, pictures, symbols, labels and links | `text.swift`, `text_drawing.swift` |
| `touch/` | Fingers, keys, pencils, focus, dragging and dropping | `touch_delivery.swift`, `gesture_values.swift` |
| `accessibility/` | What assistive tools are told | `accessibility_views.swift` |
| `programs/` | Apps, scenes, windows, documents and saved values | `scenes.swift` |
| `developer_tools_support/` | A small module of its own: previews and the names of pictures and colors | |

A view is **made** by its static `_makeView(view:inputs:)`. It gets `inputs.node`, which lives as long as the view
does: `node.kept["name"]` is for what must last, `make(child, key, inputs)` makes a view below it, and
`node.atEnd { }` runs when it is gone. `_makeView` runs again whenever the view's value, its settings or
something it read has changed. Code of the program's own runs in `node.reading { }`, so that changes of what it
reads are seen.

It returns `_ViewOutputs`: a list of entries, asked for anew by each layout, and preferences. An entry is an `Item`,
or a view that is only made when something looks for it, as the rows of a long list (`list_entries.swift`).
`_ViewOutputs { [item] }` is enough for a view of its own; `outputs.items()` makes and gives them all. An `Item` answers how
big it is for an offered size, and puts itself somewhere. A leaf is `Item.showing(uiView, inputs) { offer in size }`.
Modifiers change items: `outputs.changing { item in … }` for each one, `item.changed(size:place:)`,
`item.looking { look, rectangle in … }`, `item.with(other, alignment, isBehind:)`. `grouped(item, inputs, "name") { view in … }`
puts a part into a UIKit view of its own, for what can only be done to a whole group (clipping, blur, shadows).

`inputs.environment` holds the settings, `inputs.transaction` how the change now made moves, and
`moved(value, inputs, "name")` gives an `Animatable` value as it is on its way.
`updates.afterwards { }` runs a program's action once the screen is laid out, and
`updates.watch(node) { }` looks at each finished layout.

## Controls and touches

During placement, a control can append a `TouchArea` to its `PartsView`. Give the area the
control's node, a bounds check in the host's coordinates, and a closure that returns a fresh
`ActiveTouch.press(down:up:cancel:tolerance:)`. The press receives cancellation when the finger
moves beyond the tolerance. When a scroll takes over a SwiftUI press, call
`touchDelivery.cancel()` on the host that owns the area. UIKit controls can keep their own
touches through the host's normal hit testing.
