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

| Part | Files |
| --- | --- |
| The tree of made views, and what each keeps | `nodes.swift`, `sameness.swift` |
| Carrying out changes once a turn; the clock | `updates.swift`, `transactions.swift` |
| A view's own values and settings | `properties.swift`, `environment.swift`, `settings.swift` |
| Sizes and places | `layout.swift`, `layout_protocol.swift`, `stacks.swift`, `frames.swift`, `alignment.swift`, `traits.swift` |
| Putting UIKit views on the screen | `parts_view.swift` |
| Movement | `animation*.swift`, `movements.swift`, `animating.swift`, `geometry_effects.swift` |
| Coming and going | `transitions.swift`, `ready_transitions.swift` |
| Telling the views above | `preferences.swift`, `anchors.swift`, `geometry.swift` |

A view is **made** by its static `_makeView(view:inputs:)`. It gets `inputs.node`, which lives as long as the view
does: `node.kept["name"]` is for what must last, `make(child, key, inputs)` makes a view below it, and
`node.atEnd { }` runs when it is gone. `_makeView` runs again whenever the view's value, its settings or
something it read has changed. Code of the program's own runs in `node.reading { }`, so that changes of what it
reads are seen.

It returns `_ViewOutputs`: a list of `Item`s, asked for anew by each layout, and preferences. An `Item` answers how
big it is for an offered size, and puts itself somewhere. A leaf is `Item.showing(uiView, inputs) { offer in size }`.
Modifiers change items: `outputs.changing { item in … }` for each one, `item.changed(size:place:)`,
`item.looking { look, rectangle in … }`, `item.with(other, alignment, isBehind:)`. `grouped(item, inputs, "name") { view in … }`
puts a part into a UIKit view of its own, for what can only be done to a whole group (clipping, blur, shadows).

`inputs.environment` holds the settings, `inputs.transaction` how the change now made moves, and
`moved(value, inputs, "name")` gives an `Animatable` value as it is on its way.
`updates.afterwards { }` runs a program's action once the screen is laid out, and
`updates.watch(node) { }` looks at each finished layout.
