# Swift's open libraries for iPhone games

Games for iOS 12.2 and later expect Swift's library on the phone, at `/usr/lib/swift`, instead of
bringing it. Apple's own copy may not be shipped, but Swift is open source, so this folder builds
the same libraries from the pinned public sources.

| Library | Source |
|---|---|
| `libswiftCore`, `libswiftSwiftOnoneSupport`, `libswift_Concurrency` (`async`, actors) | Swift 6.4.4 |
| `libswift_StringProcessing`, `libswift_RegexParser`, `libswiftRegexBuilder`, `libswiftSynchronization`, `libswiftObservation` | Swift 6.4.4 |
| `libswiftDistributed` | Swift 6.4.4 |
| `libswiftSystem` | apple/swift-system 1.9.1 (Apache 2.0 with the runtime library exception) |
| `libswiftCombine` | OpenCombine, an open rebuild of Apple's Combine, with the parts it lacks (`combine/`) |
| `libswiftFoundation` | the layer of Swift 5.2.5, everything newer from apple/swift-foundation 6.4.4 with swift-collections 1.1.6, ICU 76 and swift-cmark, and our own parts (`foundation/`, `frameworks/foundation/`) |
| `libswiftSwiftUI` and the add-ons Apple keeps beside it, such as `libswift_SpriteKit_SwiftUI`, `libswift_StoreKit_SwiftUI`, `libswift_MapKit_SwiftUI` and `libswift_SwiftData_SwiftUI` | our own SwiftUI, on top of UIKit (`swiftui/`) |
| `libswiftSwiftData`, `libswift_SwiftData_CoreData` | our own, over Game Bridge's Core Data (`frameworks/swift_data/`, `frameworks/swift_data_core_data/`) |
| the layers over Apple's frameworks that Swift 5.2.5 still had, such as `libswiftUIKit` and `libswiftMetal` | Swift 5.2.5, with what came later written by us (`frameworks/`) |
| the layers it never had, such as `libswiftCryptoKit`, `libswiftGameKit` and `libswiftNaturalLanguage` | our own (`frameworks/`) |

The full list, in the order they are built, is `ORDER` in `build_layers.sh`.

| File | What |
|---|---|
| `build.sh` | builds everything on a Mac with Xcode, into `~/.cache/gamebridge/swift-libraries` |
| `fetch.sh` | gets the pinned sources and build tools, and applies the patches |
| `build_layers.sh` | builds the layers |
| `core.patch`, `layers.patch`, `foundation.patch`, `combine.patch` | our changes |
| `combine/` | the parts of Combine that OpenCombine lacks, and its license (MIT) |
| `foundation/` | which files of swift-foundation are used, how ICU and its data are built |
| `frameworks/` | our own files for a framework: a whole layer, or what we add to one of Swift's |
| `swiftui/` | our own SwiftUI: Apple's is closed and has no open rebuild |
| `shims/` | C functions the changed layers call |
| `license.txt` | Swift's license: Apache 2.0 with the runtime library exception |

## Using it

1. On a Mac with Xcode, run `./build.sh`. It needs the network the first time.
2. On another computer, copy the resulting folder to the same place there.
3. Build Game Bridge. `ios/build/swift_libraries.rs` packs the folder into it, for Linux and Android.

The phone app has them only in its engine for 64-bit games. The one for 32-bit games holds Unicorn, whose
license (GPL version 2 only) doesn't go together with Swift's, so `tools/build-app.sh` refuses to mix them.

Without the folder, Game Bridge still builds, with a warning, and these games can't start. No built
library goes into Git. `IOS_SWIFT_LIBRARIES=folder` uses another folder, for a build and for a run.

## What we change

- `core.patch`: a thread's own values are asked for by function, because Android keeps something else
  where an iPhone has them. Timers count nanoseconds, because Game Bridge's clock does.
- `layers.patch`: Xcode's compiler now looks for `CGFloat` in CoreFoundation, so it is built there and
  still answers to its old name, also in the CoreGraphics layer. The drawing calls Xcode's kit no
  longer gives come from `shims/`. An empty `NSDictionary` becomes an empty Swift one at once: today's core
  gives no storage to fill for it.
- `combine.patch`: the names and layout of OpenCombine's types become those apps built with Apple's Combine
  look for. The schedulers and publishers of Dispatch and Foundation come from the layers, which already had them.
- The layers are linked with every Apple name left open. Game Bridge finds those when it loads them.

The loader (`ios/src/loader/swift_libraries.rs`) goes by the folders an app names, as an iPhone does:
an app that looks in `/usr/lib/swift` first gets ours, even if it brings a copy for older iPhones.
The async library is always ours: only that one knows our clock. Games built for iOS 16 and later look for
the layers inside Apple's frameworks (`Foundation.framework/Foundation`); the loader looks in ours then.

## Foundation

Swift 5.2's layer holds the types whose layout old apps were built with; swift-foundation brings what came after them,
such as `FormatStyle`, `AttributedString`, `Regex` parsing of dates and `Predicate`. Both are built into one library.
Dates, numbers and texts of every language come from ICU, whose data `icu_data.py` cuts down to what Foundation asks
for. Together that makes the app about 10 MB bigger.

## Not here

- What needs Apple's servers or closed models answers as a phone without them does: no error in the app, but no result.
- Swift calls for ads and tracking are left out on purpose.
