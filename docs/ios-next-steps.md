# To do: what iPhone games still need

This is the running to-do list for the work the owner approved on 2026-12-24. It is kept up to date while the work goes
on, so another agent can pick it up at any point. The bigger picture is in [ios-modern-plan.md](ios-modern-plan.md).

## How to pick this up

1. Read [STRUCTURE.md](../STRUCTURE.md) (the project's law) and this file.
2. Run `git status` and `git log -5`. Uncommitted work belongs to the step marked "in progress" below.
3. Go on with the first box that is not ticked. The order was agreed with the owner.
4. Tick a box, and write a line in the log at the end, as soon as a thing is done and checked.

## Rules for this work

- **Clean room.** Never copy, ship or take apart Apple's own system files. File formats are learned from public
  descriptions and from files Apple's tools make out of our own pictures and programs.
- **No game files in git.** Games and saved answers stay outside the repo (`~/dev/arm32-bridge-games`,
  `~/.cache/ipa-inspect`, `~/.cache/ios-debug`).
- **General fixes only**, never for one game. What already works must keep working.
- **Check against Apple.** Our own test programs run on the owner's Mac (simulated iPhone) and on Game Bridge. The tools
  are in `~/dev/arm32-bridge-games/analysis/apple-oracle-2026-12-24/` (`both.sh NAME`, `compare.py`,
  `compare_graphics.py`). Apple's saved answers work without the Mac.
- **One review per finished step**, by Gemini 4 Neon xhigh, read-only, before the commit. Never review the same code twice.
- **Ask the owner first** before adding project tests, pushing to GitHub, using the phone, or choosing how something looks.
- Nothing may appear on the owner's screens or make a sound.

## Steps

### 1. Packed pictures (`Assets.car`): done

Modern apps keep their pictures, colors and data in one packed file. The reader is in
`ios/src/apple/graphics/asset_packs/`, the methods games call in `ios/src/apple/screens/views/named_images.rs`.

- [x] Read the pack: names, sizes, screen scales, iPhone and iPad, light and dark versions
- [x] Unpack every way of storing pixels that our own test packs show
- [x] `imageNamed:` and its bundle versions, `colorNamed:`, `NSDataAsset`, sprite atlases with cut-off edges
- [x] Compare with Apple: 2,796 of 2,831 answers agree; the rest is the test screen's size and lossy photos
- [x] Review by Neon (ten findings, all fixed), commit

Known gaps: pictures kept only as vector drawings are not drawn, 16-bit wide-color pictures are not read from packs, and HEVC photos open only on
Android 11 or newer (unchecked: needs the phone).

### 2. Newer sound system (`AVAudioEngine`): done

The code is in `ios/src/apple/audio/engine/`. Apple's answers are in `apple/engine_answers.txt`, `engine_more.txt` and
`engine_last.txt` of the comparison folder.

- [x] Formats, buffers and files (`AVAudioFormat`, `AVAudioPCMBuffer`, `AVAudioFile`)
- [x] The engine, its mixers and `AVAudioPlayerNode`
- [x] 3D sound (`AVAudioEnvironmentNode`) and the common effects
- [x] Compare with Apple (rendered to memory, no sound played): 398 of 436 answers agree
- [x] Review by Neon (15 findings), commit

Known differences: a newly added buffer starts at once instead of up to 512 frames later, Apple's three head-like 3D
ways are approximated, reverb is close but not the same, AAC files are written unpacked, and `AVAudioUnitSampler`,
`AVAudioSequencer` and `manualRenderingBlock` make no sound. Files that play are decoded on the sound thread.

### 3. Automatic screen layout (Auto Layout): done

The code is in `ios/src/apple/screens/controls/auto_layout/`. Apple's answers are in `apple/layout_answers.txt`,
`layout_more.txt`, `layout_last.txt`, `layout_file.txt` and `layout_review.txt` of the comparison folder.

- [x] The solver: rules, strengths, sizes that views ask for themselves
- [x] Layout passes, guides, safe areas, stack views, rules in nibs and storyboards
- [x] Compare frames with Apple, review, commit

Known differences:

- The safe area is the whole view, as the phone app hides bars and cutouts.
- `hasAmbiguousLayout` always says no, and Apple's private rules for its guides are not in `constraints`.
- Text heights are whole points; a switch is 51 points wide (Apple's newest: 49), a segmented control 32 high (31).
- Exact ties told from right to left without gaps between the views can go to another view.
- Rules, guides and anchors are never freed, like most of this project's own objects.

### 4. Game controllers and vibration in the phone app: done, not yet tried on the phone

- [x] Controller buttons and sticks from Android to `GCController` (`IosControllers.kt`, `game_controller/phone_input.rs`)
- [x] Vibration from `CoreHaptics`, feedback generators and the vibration sound to Android (`IosVibration.kt`,
      `haptics/output.rs`)
- [x] Compare with Apple, review, commit
- [ ] Try it on the phone with a real controller (ask first)

On the PC, `IOS_CONTROLLER='0.3 join; 1 buttons=1; 1.2 buttons=0'` plays a pretend controller (`scripted.rs`).
The on-screen `GCVirtualController` is there too (`game_controller/virtual_controller.rs`, `controls/virtual_pad.rs`).
Missing: sound-driven haptics, and release times.

### 5. Harder 3D graphics (Metal): done, except the Vulkan version

- [x] Flat colors from a triangle's first corner, as Metal does (`metal/gles_corners.rs`, `metal_shaders/air_corners.rs`)
- [x] Drawing a SpriteKit or SceneKit scene into a Metal pass (`metal/picture_passes.rs`, `scene_kit/scene_passes.rs`)
- [x] Argument buffers (`metal/argument_encoders.rs`, `metal/gles_held.rs`, `metal_shaders/air_held.rs`), indirect command
      buffers (`metal/indirect_commands.rs`), draws that read their counts from a buffer (`metal/draws_from_buffers.rs`),
      texture views (`metal/gles_views.rs`), compressed 3D and array textures
- [x] Compare with Apple, review, commit
- [ ] A Vulkan version behind the `MetalBackend` trait (plan step 7B)

Known differences: argument buffers work only for shaders Apple's tools compiled (`.metallib`), and not with textures that
are both read and written or buffers picked while the shader runs; indirect command buffers hold no compute; resetting or
copying one happens when it is asked for, not when the pass runs; a scene drawn into a pass keeps its own depth and
blending; compressed 3D textures need a chip that has them.

### 6. Apple's built-in Swift code: done

- [x] Build the open-source Swift libraries for iPhone programs (`ios/swift_libraries/README.md`: 35 of them, built on the
      Mac into `~/.cache/gamebridge/swift-libraries`, packed into Game Bridge by `ios/build/swift_libraries.rs`)
- [x] Use one where an iPhone would use its own (`ios/src/loader/swift_libraries.rs`)
- [x] The Foundation calls those libraries make (calendar searches, units, scanners, error details, link details and more)
- [x] Compare with Apple: all 297 answers of four Swift programs match (`programs/swift_*.swift` in the oracle folder)
- [x] Review, full check, commit

Known differences: SwiftUI is closed and missing (Combine comes from OpenCombine); Swift-only calls Apple's frameworks gained after Swift 5.2 are
missing (`FormatStyle`, `Locale.Currency`; Swift's open `swift-foundation` could give some); a game's own copy of the async
library is replaced by ours, because our clock counts nanoseconds; text transforms that change letters between alphabets
leave the text as it is; a change to a watched list or set is told as a whole new list; `NSOrderedCollectionDifference`
and `NSURLSessionWebSocketMessage` are missing.

### 7. Compare the rest with Apple: done

- [x] Views, layers, colors and touch settings (`view_answers`)
- [x] Springs and animation (`spring_answers`)
- [x] JavaScript (`script_answers`)
- [x] Sprites (`sprite_answers`, `sprite_more`, `sprite_bounce`)
- [x] 3D scenes (`scene_answers`, `scene_moves`, `scene_vectors`, `scene_pivot`)
- [x] Review, full check, commit

Known differences:

- Views: this PC reports a screen scale of 2 and Apple's test phone 3, so sizes in whole pixels differ; bars, pickers and
  switches keep older sizes; springs without a bounce count a little longer.
- JavaScript: error texts have other words, `Intl` and `WebAssembly` are missing, dates show no time zone name.
- Sprites: Apple's own renderer jumps ahead after a pause; ours goes on where it stopped. A ball rolls 0.5% slower than
  Apple's. Joints and tumbling boxes follow Box2D's published method, but `sprite_bodies` was not yet run on Apple's
  side, and the strengths of `SKFieldNode`'s fields are estimates until then.
- 3D scenes: a new shape's parts are cut up differently (a box has six, Apple's one), and Apple's `worldTransform` with a
  `pivot` is not what Apple draws, so ours gives what is drawn.

### 8. Ideas for later (ask the owner)

- [x] 3D scenes: animations on nodes (`addAnimation:forKey:`, `SCNTransaction`, `presentationNode`)
- [x] `MTKTextureLoader`: pictures, KTX, PVR and ASTC files, their options and smaller sizes
- [x] 3D scenes: particles, bones and shape changes (`SCNSkinner`, `SCNMorpher`), solid letters, joints, force fields
- [x] Files of Apple's scene editors: `.sks` (`sprite_kit/saved_*.rs`, `gameplay_kit/saved_scenes.rs`) and `.scn`, `.scnp`
      (`scene_kit/saved_*.rs`), through `services/system/saved_entries.rs`. The format was learned from sample files that
      open projects publish; `programs/scene_files.m` and `scene_files_3d.m` open and paint them
- [x] Skies of 3D scenes: six pictures, strips and round pictures (`scene_kit/skies.rs`), and `lightingEnvironment` as one
      even light for physically based materials (`programs/skies.m`)
- [ ] Bones, blended shapes and animations inside `.scn` files: no sample has any, so they are only named in the log
- [x] 3D physics (`scene_kit/solid_bodies/`, plain numbers, tied to the scene by `world_step.rs`): real shapes, turning,
      rubbing, piles, joints with limits and motors, cars, questions to the world (`programs/bodies_3d.m`)
- [x] What a line or a finger hits in a 3D scene, with a game's options (`scene_kit/line_hits.rs`, `programs/line_hits.m`)
- [x] Wheels of pickers follow a finger (`screens/controls/wheel_motion.rs`, `programs/wheel_pickers.m`, `date_wheels.m`)
- [x] 3D particles that bump into things, and lights of 2D scenes
- [ ] Bent sprites (`SKWarpGeometry`) in 2D scenes
- [x] Sprites: a full physics engine (real outlines, tumbling, joints, fields), in `sprite_kit/rigid_bodies/`
- [x] Tinted pictures and `maskedCorners`
- [x] GameplayKit (`services/gameplay_kit/`) and particle layers (`CAEmitterLayer`, `layers/emitter_*.rs`)
- [x] Everyday classes that only keep settings or that this phone lacks, as tables (`shared/described/`, `services/everyday/`, `services/unavailable/absent_*.rs`)
- [x] The graphics chip draws 2D and 3D scenes (`sprite_kit/chip.rs`, `scene_kit/chip.rs`, `metal/flat_pictures.rs`,
      `metal/solid_meshes.rs`); the processor still does when the chip cannot. `IOS_SPRITES_PAINTED=1` and
      `IOS_SCENES_PAINTED=1` force the processor, to compare (`programs/chip_sprites.m`, `programs/chip_scene.m`)
- [x] 3D scenes: constraints (`scene_kit/constraints.rs`, `held_nodes.rs`) and a 2D scene on top (`overlaySKScene`)
- [x] `AVQueuePlayer` and `AVPlayerLooper` (`media/media/queue_player.rs`)
- [x] `GCVirtualController`, frosted, as the owner chose (`controls/virtual_pad.rs`); not yet tried on the phone
- [ ] Lists, texts and other objects of our own end too: a list made in passing keeps a game's objects for good

## Log

- 2026-12-24: list written. Work before it is in `4b31c0a` (text, numbers, dates and Metal checked against Apple).
- 2026-12-24: step 1 done.
- 2026-12-24: packed pictures and the newer sound system done, compared and reviewed.
- 2026-12-24: automatic layout done: 493 of 542 answers as Apple's, the rest are the known differences above. The
  review's points were settled with Apple's answers (`layout_review.txt`).
- 2026-12-24: controllers and vibration done and reviewed, also for 32-bit games; not yet tried on the phone.
- 2026-12-24: harder Metal graphics done and reviewed (17 points, all settled). A few colors differ from Apple by one shade.
- 2026-12-24: Swift's open libraries done and reviewed. Its 20 points were settled with Apple's answers
  (`review_answers_two.txt`): about half were already as Apple does it, the rest are fixed.
- 2026-12-24: views, animation, JavaScript, sprites and 3D scenes compared with Apple and reviewed. The largest fixes: 3D
  objects turned the wrong way when given several angles, pushes on sprites were 150 times too strong, and the newer
  `simd` calls that Swift games use were missing.
  The review's 16 points were settled with Apple's answers (`review_answers_three.txt`): two were already as Apple
  does it. A sprite action whose curve never reaches its end goes on forever on Apple; ours finishes.
- 2026-12-24: license check. The iPhone engine is now built twice, for 64-bit games (Swift, no Unicorn) and for 32-bit
  games (Unicorn, no Swift), and the app loads the one a game needs. The table of Apple's constants was made again by
  asking the simulator: 3,050 of 3,088 values were the same, the others are explained in the tool.
- 2026-12-24: Adventure City, which ran with its own old Swift libraries, crashed once it used ours. Its Swift classes
  carry the mark for older iPhones, which Apple's runtime changes while loading; ours does now too. The game also asked
  for the environment (ours was empty), and our Foundation layer could not turn an empty dictionary into a Swift one.
  Run this game again after every change to the loader or the Swift libraries.
- 2026-12-24: the split app was tried on the Android emulator and on the Pixel 10 (as a separate trial app, removed
  again): Adventure City drew 3,978 frames in about 50 seconds with none dropped, Infinity Blade and Defense RPG ran,
  and each game loaded only its own engine. On the PC, Adventure City still crawls after about 1,000 frames; the
  emulator went past 3,500, so that comes from the PC's software drawing. Two mistakes came out of it. Swift's library
  asks objects what they are (`isNSString__` and eleven more); ours did not answer, so a Swift text never equaled the
  system's own. And labels, buttons and table rows guessed their size from an average letter, which cut "New Game" to
  "New Ga…"; they now measure the real letters.
- 2026-12-25: most of Apple's missing C functions, tinted template pictures, layers with only some corners rounded, and a
  new physics engine for sprites. Bounces and resting heights equal Apple's stored answers. Still to compare when the Mac
  is on: `sprite_bodies`, `tint_and_corners`, `c_functions`, `c_more`, `away_functions`, `scene_glides` and
  `texture_loader` (`both.sh`).
- 2026-12-25: 25 review points on the C functions settled, 3D objects can be animated, and `MTKTextureLoader`, which was
  missing altogether, reads pictures and texture files. The curve of `SCNTransaction` without one given is a guess.
- 2026-12-25: GameplayKit and particle layers written from Apple's documentation, and spring animations of views swing.
- 2026-12-25: about 190 everyday classes added (undo, file sizes, "5 minutes ago", notification buttons, photos, nearby players, ...); `programs/everyday.m` checks them.
  Not yet compared with Apple: `game_logic` and `particles`. Random numbers of a given seed differ from Apple's, and
  particles that add light (`additive`) are drawn over each other.
- 2026-12-25: 2D and 3D scenes are drawn by the graphics chip; pictures match the processor's but for edges and thin
  lines. Three mistakes came out of it. A 3D view on screen never moved: it asked a field that nobody set whether it was
  in a window. A shader with a dot size in its input was refused. And a shader function that is handed a buffer got a
  copy of all of it, which made shaders huge; it now reads the buffer itself (`metal_shaders/msl_helpers.rs`).
  Constraints are written from Apple's documentation and wait for the Mac (`scene_holds`, `chip_over`, `video_queue`).
- 2026-12-25: the review of the drawing on the graphics chip is worked in (blocks held weakly, copies let go, pictures held until they are drawn, waiting frames). New: `UIViewPropertyAnimator`, reading lists and tables from web addresses with their errors, `temporaryDirectory`. A list of 5,000 well-known calls (`programs/known_calls.m` of the check programs) found 774 absent ones; filling them is the next step, sliders and spinners first (they were never drawn).
- 2026-12-25: files of Apple's scene editors open. Their colors are mostly in the Mac's older scale (light to the power
  of 1.8), which `services/system/saved_colors.rs` turns into the iPhone's. Its base colors differ a little too; the mix
  was worked out from colors the samples hold in both ways (72 different ones). Those with a part that was cut off at 0
  or 1 can still be up to 0.25 off. Not yet compared with Apple: `scene_files`, `scene_files_3d`, `newer_2d`, `newer_3d`.
- 2026-12-25: 3D bodies had been balls and boxes that never turn; now they roll, topple, pile up, hang on joints and
  drive. In the try-out a ball rolls down a slope to 0.1% of the textbook speed, and a box dropped flat stays put. To
  ask the Mac: whether jointed bodies bump into each other, which way a car drives with a positive force, what a line
  test finds without a search mode, and whether double-sided surfaces can be hit from behind.
- 2026-12-25: 32-bit games can use the newer kits. The list of messages they may send had come from Apple's iOS 6.1
  headers alone, so SpriteKit, SceneKit, GameplayKit and drawing text with attributes were out of reach. The 3000 new
  rows of `framework_selectors.tsv` were made from the shapes of our own functions; `CGFloat` and `double`, which look
  alike there, were told apart by name and by hand. A new class needs rows there too, or 32-bit games can't use it.
  Our first own 32-bit programs check it (`programs32/` beside the other check programs: `run32.sh kits props`).
- 2026-12-25: every part of a 3D surface can be a picture now (`scene_kit/surface_pictures.rs`): glow, shine, metal,
  roughness, dark corners, tint, clearness and bumps. Before, a picture for the glow made the whole surface white.
  `scene_kit/mirrors.rs` lets metal and `reflective` surfaces show the surroundings. A mesh
  with two sets of spots drew its color picture by the second one; both are known now. Left out: a third set,
  `displacement`, and square pictures for `reflective`. To ask the Mac: `surfaces` of the check programs, above all how
  strong bumps and rough mirrors look.
- 2026-12-25: far lights and spots cast shadows in 3D scenes (`scene_kit/shadows.rs` says what a lamp looks at,
  `metal/lamp_pictures.rs` draws it). At most 3 lamps, only on the graphics chip, and only things at least half solid.
  On the way: a pass without colors kept the color picture of the pass before it, which cut it to that size. To ask the
  Mac: `shadows` of the check programs, for how soft the edges are.
- 2026-12-25: the review of the 32-bit rows is worked in: blocks a game reads back, lists of indexes of any length
  (before, only the first one crossed over), 30 calls whose values differ from class to class.
- 2026-12-25: screen elements fall, bump, hang, snap and are pushed (`screens/dynamics`, Apple's `UIDynamicAnimator`),
  moved by the same physics as 2D scenes. Left out: field behaviors, regions and groups of items (iOS 9). To ask the
  Mac: `falling` of the check programs, above all how quickly something snaps and how bouncy an item is that no
  `UIDynamicItemBehavior` has.
- 2026-12-25: tables (`screens/tables`) have headings above and below sections (the plain ones stay at the edge),
  rows and sections that come, go and move without asking for the others again, scrolling to a row, lines, arrows,
  checkmarks and "i" buttons, and deleting by hand (round buttons, or a swipe to the left). Left out: the index at
  the right side, handles for moving rows, own swipe buttons (iOS 11). To ask the Mac: `tables` of the check
  programs, above all the looks and heights of headings.
- 2026-12-25: about 110 classes games may name and hand around (`services/newer/absent_*`, `controls/modern/menus`,
  `core_data/newer/{durations,pipes}`): menus, pickers, spoken elements, cloud records, calls, passes, maps, recording
  and writing films. They keep values and answer "not available"; real are `NSDateComponentsFormatter`, `NSPipe`,
  `NSValueTransformer` and `MPMediaItemArtwork`. To ask the Mac: `more_classes` of the check programs.
- 2026-12-25: the review of surfaces and shadows is worked in. Pictures that hold numbers (roughness, bumps, ...) are
  copied to the chip as they are, so that a clear spot keeps its numbers; a struct a shader reads by a running number
  is only as large as it is, not 16 KB.
- 2026-12-25: games' own objects are saved in real files (`core_data/saved_objects`, Apple's Core Data): models from
  compiled files or made in code, contexts with parents and queues of their own, checks before saving, both ends of
  relationships, conflicts and their five policies, searches, changes of many rows at once, tables that follow a
  search, and files of an older version brought up to date. The database has an iPhone's layout, so a saved game that
  comes from an iPhone can be read. All rows of a store are kept in memory. The methods a game only declares
  (`@dynamic`, `@NSManaged`) are made for each class. Left out: undo, mapping models, the history of changes, syncing
  with iCloud, and reading one-file stores (`NSBinaryStoreType`) written by an iPhone. Our version hashes differ from
  Apple's, so files are compared by their tables instead. To ask the Mac: `saved_objects` of the check programs, and a
  store made there to read here.
- 2026-12-25: the review of tables, falling elements and the 110 classes is worked in. A table can be loaded again from
  within any of its questions, a negative height stands for the usual one, long tables cost no more than short ones
  while they scroll, screens that close by themselves do so, and what fails says why. Not taken over: friction 0.2 as
  the first value of `UIDynamicItemBehavior` (Apple's documentation says 0) and bumps between joined items (unknown).
- 2026-12-25: `NSDictionary`, `NSSet`, `NSCache` and `NSCountedSet` find things by hash (`core_data/collections/table.rs`),
  and the C dictionaries and sets without functions of their own do too (`core_foundation/places.rs`). Before, each
  look-up went through the whole list. Up to 8 entries are still looked at one by one, which is quicker. Lists, dates,
  links and bytes that are equal have the same `-hash` now. Speed and answers: `big_tables` and `small_tables` of the
  check programs.
- 2026-12-25: work that got slower much faster than it grew is mended: notifications with many names, map and hash
  tables, work queues with hundreds of tasks, delayed calls, and sorting by a value (asked for once for each object
  now). A game's comparison that contradicts itself can't end the game any more. To look for more of these: `growth`,
  `growth_more` and, for 32-bit games, `growth32` of the check programs. They run each job at one size and at four
  times that size; about 4 times the time is right. Known and left: rich texts with hundreds of parts.
- 2026-12-25: the Mac was on again, and everything above that waited for it was measured there; ours was changed to what
  Apple does. Physics of 2D and 3D scenes, snapping elements and motion curves follow the measured numbers. 3D light has
  Apple's older way (sums of colors as they are) and its newer one (as light), picked as Apple picks it. Lamps fade by
  distance, and rough and shiny surfaces were fitted to measured pictures; fully rough ones can still be up to 11 shades
  off.
- 2026-12-25: 2D scenes mix, cut out and light as Apple's do: `multiply` darkens fully where a picture is see-through, a
  cut-out has a hard edge at a mask strength of 5%, and pieces that shine inside it mix with what is behind. Lights and
  their shadows are only on the graphics chip. Check programs: `chip_sprites`, `newer_2d`, `lights_2d`, `crops`,
  `crops_more`.
- 2026-12-25: many of Core Image's filters (`graphics/core_image`), by measured formulas; the photo looks are close,
  not exact. Not made: crystallize, pointillize, hexagons, screens, kaleidoscope, vortex, comic, thermal, X-ray, dither,
  depth of field, noise reduction, spotlight, perspective correction and most transitions.
- 2026-12-25: fonts measure like Apple's, symbols have drawings of our own, and bars, text boxes, search boxes and layers
  with soft corners look as measured.
- 2026-12-25: about 250 small C functions and the real contents of about 4,300 named values
  (`shared/sdk_constants.tsv`; `all_constants` of the check programs compares them). Beware: code of ours that compares
  with such a value must use its contents, not its name.
- 2026-12-25: file and web streams of the C layer tell their listener what happens (`core_foundation/stream_clients.rs`),
  which older download libraries wait for. Real connections to other computers through them are not made; they answer
  "network unreachable". Map distances (`services/map_math.rs`) are as Apple's, and an address book is empty.
- 2026-12-25: the last two reviews (drawing; everything else) are worked in: 21 of 23 points, the other two were refuted by
  Apple's simulator (`review_answers_four`, `review_answers_five`, `lights_inside` of the check programs). Look up a
  dictionary by a name with `collections::dictionary_named`, which leaves no string behind.
- 2026-12-25: in 64-bit games the game's own objects end when their last holder lets go (`shared/game_objects.rs`,
  `apple_objects/endings.rs`), as measured with `object_lives`. Our own objects (lists, texts, sprites' actions) still
  stay for good, and so does what they hold. When code of ours stores a game's object, it keeps it (`counted::keep`,
  `property_set_object`) or, for a delegate, tells `note_named`. A message to an ended object answers nil and is named
  once in the log ("ended object:"). `IOS_KEEP_OBJECTS=1` turns the ending off, to compare.
  Endings run only at safe points: while our own code lets go of something (`counted::release`, `block_release`) they
  wait, as it may hold a lock; what the game calls (`release_for_game`, `_Block_release`) runs them before it returns.
- 2026-12-25: `touch::deliver_in` takes the main thread's turn in tests (`run_loop::main_turn`): a finger that goes down
  stops every scroll that coasts, another test's too, which made `flick_coasts_and_stops` fail by chance.
- 2026-12-25: the on-screen controller lies in a window of our own above the game's (`views::set_overlay`), laid out and
  drawn with the game's windows (`views::drawn_windows`) and asked first about new fingers (`touch::window_under`).
  The game's windows, views and gestures know nothing of it. Its parts stay while a game changes their settings, so a
  held button stays held. Apple says "became current" before "connected", now followed for every controller.
- 2026-12-25: `NSObject`'s own `-retain`, `-release`, `-autorelease` and `-retainCount` also count the objects of our counted
  classes (`counted::count_class`); a class needs no methods of its own for that.
- 2026-12-25: `UIApplicationMain` puts a pool around the launch, so what a game lets go of while it starts really goes.
  A game window that ends leaves the list of windows and hands on the key window (`views/window.rs`, `window_ended`).
- 2026-12-25: code that reads a thread's keys straight from `TPIDRRO_EL0` (Unity 2021 and newer do) works: every such read
  in a loaded file jumps to a stub that gives our own per-thread table (`loader/thread_storage_reads.rs`,
  `threads/storage_table.rs`). Linux keeps that register 0, and it can't be set from a program.
- 2026-12-25: `NSBundle` knows a current iPhone's frameworks for programs built with the iOS 7 kit or later
  (`foundation/bundle_frameworks.rs`): Unity opens Metal's before it picks how to draw.
  Only a program linked with Metal is told of it: the first Unity versions with Metal crash there with our shaders and
  draw well with OpenGL ES (Crowntakers, Wizards).
- 2026-12-25: `class_conformsToProtocol` looks only at the class itself, as Apple's does; its parents are asked by
  `+conformsToProtocol:` (Firebase walks the parents and never ended).
- 2026-12-25: `NSURLSession` tells a game how a request goes on the session's `delegateQueue`, never on the main thread
  unless asked (`web/session_delivery.rs`): response, data, end; a stopped task ends with -999; a closed session says so.
  Each task tells one thing at a time. Not done: a 32-bit game isn't asked after the response, since it can't call a block of ours.
- 2026-12-25: gzip answers are unpacked before a game sees them (`Response::unpacked_body`); `WKWebView` knows its
  browser name (`controls/browser_names.rs`).
- 2026-12-25: Arrow Quest needs its server: it plays only with Offline Play on "Record" (which goes online).
- 2026-12-26: ad services are skipped in every iPhone game, never supported (owner's rule): each class of theirs answers
  nothing (`apple_objects/runtime/ad_services.rs`, for 32-bit games `objects/bridge`). To add one, name a class only it has
  and how its classes begin. `IOS_KEEP_ADS=1` leaves them working, to compare. Games copy the answers without a look, so
  `strlen`, `strcpy` and `strdup` take a missing text as empty (64-bit games; not done for 32-bit ones).
- 2026-12-26: a game is told a system version it can run on: 6.1 if built with the iOS 6 kit or older, else 8.2 or the
  least it asks for, whichever is newer (`views/device.rs`, `core_data/system_version.rs`).
- 2026-12-26: the script engine is a patched copy in `vendor/rquickjs-sys` (long text patterns).
- 2026-12-26: shaders of newer Unity versions use function constants (`metal_shaders/msl_constants.rs`); a film can be
  played through a composition (`video_assets/compositions.rs`), and its sound is never handed to the game.
- 2026-12-26: message boxes higher than the screen scroll as Apple's do, measured with `long_boxes` of the check programs
  (`controls/alert_drawing.rs`, `keep_on_screen`); before, the last buttons were out of reach.
- 2026-12-26: `SecItem…` calls take every `kSecUse…` key as an option, not as a part of the item. Before, a much used
  storage library never found its own items again, so a stored value could not be changed.
- 2026-12-26: Shadow Fight 2 plays (story, training room), Shadow Fight 3 gets through its fighter screen, name and intro film, both on "Record".
  Shadow Fight 4 runs, but its server turns version 1.8.20 away.
- 2026-12-26: a film whose bytes the game hands over itself (`AVAssetResourceLoader`, Unity's films inside its data files)
  is asked for once, kept in the game's `tmp/.gamebridge-films` and opened like any other (`video_assets/game_fed.rs`).
- 2026-12-26: Shadow Fight 3 can stop after its name box in hidden PC runs: "Object has not been locked by this thread"
  from many threads. The cause is the PC's imitation of the phone's chip: qemu's `stlxr` compares only the value, so two
  threads can take the same lock off Unity's list of free locks (on one core too, when a thread is put aside midway).
  Two runs with a test copy that takes locks off one at a time passed, and two that never reuse a lock; all four unchanged runs failed.
  A real chip refuses such a store: on the Pixel 10 the unchanged game goes on without one such error.
- 2026-12-26: Shadow Fight 2 plays on the Pixel 10, also in Offline Play. Shadow Fight 3 ends after its intro film (seen on
  the PC): its server asks for a newer version of the game, as Shadow Fight 4's does. In Offline Play it can't connect.
- 2026-12-26: Android hears how much work each frame is (`graphics/frame_power.rs`), so a game just short of the screen's rate
  gets a faster processor. Shadow Fight 2's first fight on the Pixel 10: 94 frames a second without it
  (`IOS_FRAME_POWER=0`), 116 and 118 with it, all at 37-38 °C and thermal status 0. Long play is not measured yet.
- 2026-12-26: games are told the real height of the phone's keyboard (`typing.rs`, `keyboard_reaches`); with Apple's
  fixed 162 points a Unity game's typing box was hidden behind it. The show notifications come again when it changes size.
