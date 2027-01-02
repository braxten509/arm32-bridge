# Running 64-bit iPhone games (ios/)

Goal: play old iPhone games on the Pixel through Game Bridge. First targets
are Infinity Blade II and III (Unreal Engine 3), which ship 64-bit ARM code
next to their 32-bit code. That 64-bit code runs straight on the phone's own
processor; nothing is translated. The work is pretending to be an iPhone:
loading Apple's program format and standing in for the Apple system parts
the game calls.

Infinity Blade: Dungeons ships 32-bit code only and will later go through
the bridge's 32-bit translator instead.

## How it works

| Part | File | What it does |
|---|---|---|
| Program reader | `src/macho.rs` | Reads Apple's program format (Mach-O): the 64-bit part of a universal file, segments, sections, symbols, entry point, and the dyld fix-up lists (rebase, bind, lazy, weak). Newer "chained" fix-ups are not read yet (not needed for these games). |
| Loader | `src/loader.rs` | Places the program in memory, applies fix-ups, connects every import to a stand-in, sets memory access. |
| Stand-in table | `src/symbols.rs` | Apple name → address of our version. |
| Missing pieces | `src/trap.rs` | A small code stub per missing function that names it when called. Default: stop there. With `--keep-going`: return 0 and continue (used to list missing pieces, never for play). |
| Objective-C | `src/objc/` | Reads Apple's 64-bit class layout (class_t, class_ro_t, method lists, categories, protocols), makes selectors shared, moves game fields up when our parent class is bigger (as Apple's runtime does), runs `+load` and `+initialize`, `objc_msgSend` in assembly. Our Apple classes use the same layout, so game classes can be children of ours. |
| C library | `src/libsystem/` | Apple's libc, threads, Mach calls, dispatch, blocks. Apple-only differences handled here: extra (variadic) arguments are passed on the stack in 8-byte slots (`variadic!` trampolines + `varargs.rs`), different `struct stat`/`dirent` layouts, file flag and error numbers, Apple's static lock values and lock type numbers, a 192-byte `setjmp` buffer, character tables (`_DefaultRuneLocale`). |
| C++ runtime | `src/cxx.rs`, `cxxrt/` | For games linking Apple's GNU libstdc++ (libstdc++.6): Apple's own libstdc++ 4.2.1 source with GCC's libsupc++, built with Apple's arm64 layouts (copy-on-write strings, streams, locale, type info) and kept private. Real C++ throw/catch: GCC's DWARF unwinder plus Apple compact unwind reading for game code; Objective-C exceptions ride on it as in Apple's objc4. Only game and runtime frames are unwound; an exception that would cross Game Bridge or system code with no handler before it is uncaught (STOP). See `cxxrt/README.md`. |
| Apple classes | `src/fw/` | NSObject, NSString, NSArray/NSDictionary/NSNumber/NSEnumerator, NSData, NSBundle, NSUserDefaults (saved as a property list), NSNotificationCenter, NSProcessInfo, NSLog, property lists (XML and binary), UIApplication/UIApplicationMain. |
| Start-up | `src/run.rs` | Stand-ins ready → load → `+load` → C++ start-up functions → `main()`. |

The game sees real folders directly. Its writable home folder (Documents,
Library, tmp) is `$IOS_HOME`, or
`~/.local/share/gamebridge-ios/<bundle id>/` by default.

## Running on the PC

```bash
ios/tools/build-pc.sh -p gamebridge-ios
qemu-aarch64 -L ~/.cache/aarch64-sysroot \
  target/aarch64-unknown-linux-gnu/release/ios-run \
  run <unpacked ipa>/Payload/SwordGame.app [--keep-going]
```

`IOS_LIST_MISSING=1` prints every missing import at the end.
A game is told it runs on the iPhone of its own time, by the SDK it was built with and the screen
it was made for (`ios/src/apple_system/phone_models.rs`); `IOS_DEVICE` names another model.
`IOS_SCREEN` sets the screen (default `568x320@2`, landscape). A game built
with an iOS 7 or older SDK (`DTSDKName` in its Info.plist) gets old-iPhone
screen rules: `UIScreen` and a full-screen `UIWindow` report portrait bounds
even in a landscape game, while the picture and touches follow its interface
orientation. A linked child controller's zero-origin, untransformed,
exact portrait-sized view in a landscape-height parent is turned to that
orientation when attached. Newer games are unchanged.
`IOS_RUN_SECONDS` ends the run loop after that many seconds.

Or build and run in one go (log in `~/.cache/ios-run.log`):

```bash
IOS_RUN_SECONDS=15 ios/tools/run-pc.sh <App>.app [--keep-going]
```

A test never waits: each tap goes out the moment the log line of its
screen is written (from inside that log call), and the run ends the moment
the check passes (the run seconds are then only the cap for a broken test).
Each game screen logs `screen shown: <controller class>` once it has
appeared and been drawn, and every test tap logs `screen drawn after tap at
x,y` once the screen it led to is drawn (both need a screen: the phone's, or
`IOS_FRAMES_DIR` on the PC):

```bash
IOS_TAPS="on=screen shown: DungeonHeroViewController=>283,211;on=screen drawn after tap at 283,211=>389,297" \
IOS_STOP_AFTER="graphics: frame 1 shown" \
IOS_RUN_SECONDS=240 ios/tools/run-pc.sh <App>.app [--keep-going]
```

`on=` (or the older `after=`) takes a plain part of a line (not a pattern)
and ends at `=>`; steps go in order. There are no fixed-time taps: a step
whose line never comes is never tapped, and the run cap ends the test.
A `jump=` step goes as soon as its line comes even while earlier steps
still wait, dropping them (walks on random maps: repeat a walking step on
a line that keeps coming, then `jump=segue ShowBattleIntroView=>...`).
Replace the point with `turn=<1..4>` (`UIInterfaceOrientation`: 1 upright,
2 upside-down, 3 landscape-right, 4 landscape-left) to rotate the PC screen
the way `nativeDisplayTurned` does on Android, logging `test turn: way N, WxH`
and `screen drawn after turn to N`.

Check that our fix-up lists match Apple's tool exactly:

```bash
ios/tools/check-fixups.sh <App>.app/<program>
```

## Step 1 result (2026-10-18)

- Fix-up lists match `llvm-objdump` exactly. IB2: 227,831 rebases,
  2,528 binds, 443 lazy, 7,281 weak. IB3: 257,034 / 4,638 / 523 / 7,616.
- IB2 in strict mode (nothing faked): the 140 game classes are read, both
  `+load` methods and all 106 C++ start-up functions run, then `main`,
  `UIApplicationMain`, and the game's own
  `-[IPhoneAppDelegate application:didFinishLaunchingWithOptions:]`.
  It stops inside it at the first missing piece, `+[UIDevice currentDevice]`.
- IB3 reaches the same point with no extra work.

Known shortcuts in step 1 (to fix in later steps):
- Objects are never freed (`retain`/`release` do nothing).
- Objective-C and C++ exceptions stop the run.
- The game's crash handlers (signals, Mach exception ports) are not installed.
- No run loop yet: `dispatch_async` to the main queue only queues work, and
  start-up ends after `didFinishLaunching`.
- `__error` gives the right Apple error number right after a failed call;
  a value the game writes there itself is not kept.

## Step 2 result (2026-10-18)

IB2 in strict mode: `didFinishLaunching` returns, `applicationDidBecomeActive:`
runs, the main run loop fires timers and queued work, and the engine thread
(`-[IPhoneAppDelegate MainUE3GameThread:]`) starts, logs
`This device is [iPhone6,1] ... scale is 2.000000` and starts its own
threads. The first stop is graphics: `glGenRenderbuffers` in
`-[EAGLView CreateFramebuffer:]` (step 3).

Added: UIKit basics (UIScreen, UIDevice, UIView/UIWindow/UIViewController,
CALayer/CAEAGLLayer, UIImage, UIColor), geometry functions, run loop,
NSTimer, CADisplayLink, NSThread, main-thread calls, locks and conditions,
NSSet, NSURL, NSDate, NSError, NSFileManager, NSLocale, regular expressions,
SQLite (built in), keychain kept in `<home>/Library/keychain.plist`, audio
session, video and sound stand-ins (nothing shown or heard yet), network
checks that always say "offline", web requests that fail as offline.

IB3 also reaches its run loop; its first stop is Game Center
(`+[GKLocalPlayer localPlayer]`), which belongs to step 5.

Still shortcuts after step 2:
- Videos are skipped (the game is told they finished). No sound.
- Network is always offline.
- Objects are still never freed.

Every import the program has that we don't (IB2): 202 functions, 38 data
symbols, 90 classes. Largest groups: OpenGL ES (`gl*`, passes almost
straight through), Core Graphics, CF/Foundation basics, AudioToolbox
(AUGraph), sockets/reachability, CommonCrypto (MD5/SHA1/HMAC/AES), keychain,
Game Center, StoreKit, iAd, Twitter, mail.

## Step 3 progress (2026-10-18)

On the PC (qemu with Mesa drawing in software, no window) IB2 now draws:
the intro scene (castle walls, the skip arrows) shows from about frame 20,
with no OpenGL errors. Frame 1 comes about 115 s into a qemu run; after
that about one frame a second (the phone will be far faster).

Added: OpenGL ES through the system library (Apple and extension names
mapped to ES 3), EAGLContext on EGL (shared contexts, handing a context
from the main thread to the engine thread), the iPhone 5s extension list
and limits, PVRTC textures decoded when the chip can't read them, BGRA
textures, shader fixes Mesa needs, frames saved as PNG pictures, touches
(`UITouch`/`UIEvent`, test taps), CommonCrypto hashes, JSON, archiving of
property lists, time zones, pasteboard, motion (reports "not available"),
and an Android screen (`IosGameActivity`) that runs the game in a window.

Bugs found on the way (details in `ios/DEBUGGING.md`):
- Reporting the PC's extension list made the game size textures for one
  format and fill them with another (memory corruption).
- KVO change keys had the wrong text, so the startup movie never started
  and the game waited for it forever.
- `pthread_mach_thread_np` answered for the calling thread instead of the
  asked one, so the engine thread thought it was the rendering thread and
  drew with no context.

Test switches: `IOS_FAILED_SHADERS` (a folder for shader sources that could
not be translated), `IOS_FRAMES_DIR` (save frames), `IOS_FRAME_EVERY` (default
60), `IOS_FRAME_LIMIT` (stop after that many frames), `IOS_TAPS`
(`"on=screen shown: IntroViewController=>505,29;on=the menu=>389,297>400,300"`
in points: a tap the moment a log line holds the text after `on=`; a swipe
goes from x,y to x2,y2; `turn=<1..4>` rotates the screen to that
`UIInterfaceOrientation`), `IOS_STOP_AFTER` (ends the run, code 0, as soon as a log line holds that
text), `IOS_STACKS_AT` (every thread's call chain
at that time). Tests wait for lines, not seconds: a tap waits for the
screen it needs, so a slow start costs nothing and a happy run ends the
moment its check passes; a fixed second is only a guess, and a wrong guess
wastes the whole run. On the phone: `ios/tools/run-phone.sh <App>.app` (no
window; frames and log copied back).

A second-model review found 11 problems; all are fixed: texture uploads
now follow the game's row layout and pixel buffers, frame saving can't
overrun its memory, loading contexts get their own surface instead of the
window's, context hand-overs can't go stale, keyed archives use Apple's
real format (Apple-made archives read correctly), JSON is checked as
strictly as Apple does, unchanged fingers report "stationary", the game
screen follows window size changes, and the game screen is private to
Game Bridge (other apps can't start it with a folder of their choosing).

On the Android emulator (2026-10-18, x86_64 image running our ARM code
through Android's own ARM translation, host graphics card): IB2 runs in
Game Bridge's game screen at about 60 frames a second, plays its whole
opening scene, and is playable: tapping the move circle walks the knight
to the first fight, and holding the block button blocks. Frame 1 comes
about 9 s after start.

Emulator test recipe (AVD `ios_bridge_test`: android-36 x86_64, 16 GB
data, 6 GB memory, port 5562, `-gpu host`):
- No window: `ANDROID_SERIAL=emulator-5562 ios/tools/run-phone.sh <App>.app`
  (the game folder is copied to /sdcard/Download/ios once).
- In the window: `tools/build-app.sh`, `adb install -r`, `adb root`,
  `appops set dev.braxten.gamebridge MANAGE_EXTERNAL_STORAGE allow`, then
  `am start -n dev.braxten.gamebridge/.IosGameActivity --es app
  /sdcard/Download/ios/SwordGame.app` (root can open the private screen).
  Log: /data/data/dev.braxten.gamebridge/files/ios/<name>/ios-run.log.
  Test switches: `setprop debug.gamebridge.ios.env "KEY=value;..."`.

Fixed on the way: the window context must keep one surface (moving the
screen context from a private surface to the window lost its bound
renderbuffer on the emulator, so the game read a 0x0 screen and never
drew); small PVRTC mipmap levels; `-[NSFileManager
stringWithFileSystemRepresentation:length:]`.

On the Pixel 10 (2026-10-18, no window): IB2 starts, draws correctly with
no OpenGL errors, first frame at 7.6 s, then about 55 frames a second.

Starting a game on the phone: Game Bridge's search lists every unpacked
iPhone game (a folder ending in `.app` with 64-bit code, for example
`Download/ios/SwordGame.app`) as a card with its own name and icon and a
Play button. Press and hold the card for "Add to home screen" (the game's
own icon); after the first play the game also shows when you press and
hold Game Bridge's icon. The game screen runs as its own task, and opening
it again goes back to the running game.

## Step 4 result (2026-10-18): sound and videos

Sound (`src/fw/sound.rs`): the game's audio graph (3D and multichannel
mixers whose inputs ask the game for samples) and its music players
(`AVAudioPlayer`, MP3 and WAV) are mixed into one stereo stream played
through Android's low-latency output (AAudio). PC and no-window phone runs
pull the stream in real time instead; `IOS_SOUND_FILE` (or `IOS_SOUND=1`
for `run-phone.sh`) saves it as a WAV file.

- Music is decoded by one worker thread per player into a short queue
  (0.75 s). The sound thread never reads files, decodes, or waits for a
  player: a busy player is skipped for one turn.
- Stopping or disposing a graph waits until no game callback is running,
  so the game can free its sound data right after.
- 3D mixer: direction, distance (Apple's default inverse curve), gain,
  playback rate, on/off. Multichannel mixer: volume, pan, on/off. Reading
  a setting back gives what was set. A muted input keeps playing silently,
  so it keeps its place.
- Input formats this layer can't read (big-endian, signed 8-bit, unsigned
  16-bit, more than 8 channels) are refused when set instead of playing
  noise. Buffers the game hands back are checked against their real size.
- `currentTime`, looping and seeking follow what is actually heard.
- If the sound device goes away (headphones), it is reopened, retrying
  until it works.

Videos (`src/fw/media.rs`, `IosGameActivity`): `AVPlayer` videos play in
Android's own video player over the game, black around them. Touches
still reach the game, so its own skip handling runs. Pause holds the
picture and play goes on from there. The video goes away when the game
removes the view showing it, changes the player's item or layer, or the
video ends (then the game gets its "played to the end" message). Without
the phone app (PC and no-window tests) videos are skipped: the game is
told at once that they ended.

On the emulator the startup movie and the opening cine play with picture
and sound, and the game carries on when each ends. The cine's skip button
works when held (a quick tap doesn't skip, as in the game itself). A second-model review
found 15 problems; all are fixed. Unit tests: the mixer (pan, resampling,
on/off) and the music player (time, loops, seeking, end).

## Plan to play IB2 and IB3 on the phone (approved 2026-10-18)

Rule: Game Bridge will run more iPhone games later. Nothing is made for one
game only; anything that would be, the owner decides first.

1. Fix the IB2 crash when the second fight loads (Pixel, drawing thread,
   a call through a game object holding junk). Reproduce with the owner's
   save on the PC/emulator, log in `ios/DEBUGGING.md`. Done: the second
   fight loads 3 times in a row, then 30 minutes of play, no crash.
2. Sharper picture and speed: report a screen that matches the phone
   (2424x1080 on the Pixel 10, not 1136x640 with bars), maybe a newer
   device so the game picks better textures and edges; the owner picks
   from side-by-side pictures with frame rates. Done: full-screen sharp
   picture, steady 60+ fps, no repeated pauses over 50 ms in fights.
3. IB2 everyday play: leaving and coming back resumes the game; Android's
   edge swipes don't eat sword swipes; the missing Apple pieces (alerts,
   Game Center and store answering "not available", ...) filled in; saves
   survive updates and are in Game Bridge's backups; a crash shows a
   message and leaves a log readable without root. Done: the story plays
   through with no crash, resume works, an update keeps the save.
   Research (2026-10-18, details and scratch tools in
   ~/.cache/ios-debug/res-research/): UE3 draws at UIScreen bounds (read
   once in -[IPhoneViewController loadView]) x the per-device
   `MobileContentScaleFactor` (iPhone 5s: 2.0), read back from the
   renderbuffer; touches use the same factor. hw.machine picks the
   settings section (IB2 parses one digit: iPhone10+ = unsupported; IB3
   falls back to iPhone6/6 Plus). Coalesced_*.bin are AES-256-ECB with a
   key in the program. Options: report the window's shape (`1212x540@2`
   = native 2424x1080, ~3.6x the pixels; camera keeps its horizontal view,
   so ~21% less vertical view at 20:9), the same at a fraction with a
   smooth stretch, or 16:9 at full height (`960x540@2`, bars stay). Config
   also has bSmoothFrameRate=TRUE, MaxSmoothedFrameRate=30 (check).
   HUD (2026-10-18, scripts read with ~/.cache/ios-debug/hud-research/
   ubc.py; IB2 packages are uncompressed): `SwordPC.AdjustHUDRenderSize`
   lays the HUD out full-screen only when 1.7 < width/height < 1.8 (or
   exactly 1.5); otherwise it uses a 3:2 "iPad" box fitted to the width,
   which on wider screens is taller than the screen, so health bars,
   buttons and their tap areas go off the top and bottom. Measured on the
   Pixel: 960x540@2 full HUD, 1000x540@2 already clipped, 2.24:1 none.
   Rule the owner chose (option B, commit 6ae0c4a): like iOS, an app with
   no launch storyboard keeps the shape of its largest launch image (IB2:
   Default-568h = 16:9), drawn at the phone's real height with side bars
   (Pixel: 1920x1080). All sizes ran ~57-59 fps.
4. IB3: PC, then emulator, then Pixel (Game Center first), then steps 1-3
   for it. Done: the same checks as IB2.
5. Second-model review of everything, all tests, docs, commit. Pushing is
   the owner's call.

Progress (2026-10-18, night):
- Every frame gap over 50 ms is logged (`graphics: slow frame ...`), and
  time spent away from the game isn't counted. IB2 on the Pixel window, 10
  minute fight from the owner's save: 60 fps, no crash, one 52.6 ms frame
  in play; the other slow frames are the first load and one map load
  (`MapLoad.png` beside it in the log).
- Resume on the Pixel: Home and back twice, the same game process goes on
  drawing in the same fight (`~/.cache/ios-debug/phone-resume.sh`).
- Edge swipes: the owner never had a swipe taken by Android; no change.
- Frame rate (owner chose: every Unreal game, up to the screen's top
  rate): UE3 reads `CookedIPhone/UE3CommandLine.txt`, whose `-exec=` file
  (`Binaries/Commands.txt` in these copies) sets
  `Engine MaxSmoothedFrameRate` (IB2: 62, IB3: 240, UE3 default 30). The
  game now reads copies of both with `Set Engine MaxSmoothedFrameRate
  <screen Hz + 2>` added (`ios/src/fw/paths.rs`; the game's files are not
  changed), and the game screen asks Android for its fastest mode at the
  current resolution (`IosGameActivity.useTopRefreshRate`, rate passed in
  as IOS_SCREEN_HZ). Our 60 Hz display link does not hold UE3 back. IB2
  on the Pixel window, 10 minute fight: 119.6 fps, no crash, no slow
  frame in play (first load and one map load only), battery 32.6 to
  36.6 C, Android thermal status 0 throughout (phone-window.sh now logs
  heat.txt and screen-mode.txt).
- IB3 crash on closing a menu (two phone reports, 2026-12-25 and 26, both in
  `UTexture2D::LoadTextureResources`): opening a menu, the game unloads
  scenery pictures and keeps them in `SwordEngine.WorldTexturesUnloaded`, a
  native list its garbage collector does not follow. It picks from every
  picture in memory, also leftovers nothing uses (a beaten boss). One
  collected while the menu is open is a freed pointer when the menu closes.
  This is the likely cause: the crash itself was never repeated in test runs.
  The app's "Menu crash fix" switch (IB3 only, on by default) adds
  `Set SwordEngine UnloadableTextureGroups ()` to the game's commands
  through IOS_UNREAL_COMMAND, so that list stays empty (48 pictures before,
  0 after, read from the running game on the Pixel).
- IB3: Game Center (`fw/gamekit.rs`) and the store (`fw/storekit.rs`)
  answer "not available" as on an offline iPhone; ARC calls, `puts`,
  `CMTimeGetSeconds`/`kCMTimeZero`, `UILocalNotification` added. IB3 ran
  10 minutes on the PC with no stop, and on the emulator plays its start
  video, sound, opening scene and first fight. Both games ship as
  `SwordGame.app` and the save folder is named after the game folder, so
  IB3 is copied as `InfinityBlade3.app` to keep the saves apart.
- IB3 on the Pixel window (new game, sound muted): start video, opening,
  first fight; 4 minute fight test (`~/.cache/ios-debug/px-ib3-fight.sh`)
  ~116 fps, no crash, one 63.9 ms frame in play, battery up to 37.8 C,
  thermal status 0. The copy of its commands keeps all its own lines with
  ours last.
- Second-model review (Claude Opus, read-only, of a80d430): no crash-level
  bugs. Fixed: copies are only made where the game's own file is (a folder
  it merely tries stays missing), `\` in -exec= and absolute paths, UTF-16
  (both byte orders) command lines, -exec= put on the first line, each copy
  made once under a lock (threads asking together got a half-written or
  missing file), fast screen mode only for UE3 games (a 60 fps game on a
  90/144 Hz screen would judder), rate rounded, more Game Center/store
  answers (achievements, scores, listeners, mutable payments).
- Seen on the Pixel in every run during a phone call (IB2 and IB3, all
  with the new build; not on the emulator with the same build, not in the
  Pixel runs before the call): Android keeps the status bar shown over the
  game ("ShowingTransientControlTarget"), covering the health numbers.
  The owner saw it gone after the call: it comes from the call, not
  from the build; no change.

IB1 (Community Patch v2.5 IPA, 2026-10-18): has an arm64 program; ships as
`SwordGame.app` too, so it lives at `Download/ios/InfinityBlade1.app`.
It needed OpenAL (`fw/openal.rs`, mixed into the shared output),
MPMoviePlayerController (looping loading video, same video screen as
AVPlayer), UIActivityIndicatorView, UIAccelerometer and image views that
ignore touches by default (its loading picture took the start tap). On
the emulator: loading video, start screen (tap to start), opening scene
with OpenAL sound mixed ("OpenAL: first sound mixed into the output"),
60 fps. Not tested on the Pixel. Our layer doesn't draw UIKit views, so
UIKit-only pictures (IB1's Start button image) don't show.
Also fixed: leaving during a video left Android's VideoView paused at its
start after coming back, so the game waited on a black screen
(IosGameActivity keeps the video's place and starts it again).

Each iPhone game is its own app (owner's choice, 2026-10-18): a tiny app
with the game's name and icon in the app list and on the home screen.
It only opens the game in Game Bridge (exported `OpenIphoneGame`, which
takes game folders on shared storage only and asks the user before opening
one Game Bridge didn't set up or whose program changed, see
`TrustedGames.kt`), so saves and backups stay
in Game Bridge. The app is the template `assets/iphone-launcher.apk`
(source `android/iphone-launcher`, built by
`tools/build-iphone-launcher.sh`); Game Bridge replaces its package name
(`dev.braxten.gamebridge.iphone.<game id>`), name, folder and a stamp in
the compiled manifest's string pool, swaps in the game's icon, signs it
with its own key and installs it (`IphoneApps.kt`). After each search it
makes or updates the app of every game whose stamp differs; Android asks
once per new game, updates go through silently. A "no" is remembered;
the card's menu then has "Install app". Cards have "Rename" (names in
the "iphone-names" settings, applied after the search's kept results);
the new name goes to the card, the game's app and the game screen.
Emulator: all three apps installed, opening the IB3 app starts IB3.

IB1 crash after the first fight's cutscene (2026-10-19): the game saves
with CCCrypt (Apple's encryption) and our stand-in answered "done" with
no output, so it read a null save. `fw/crypto.rs` now does CCCrypt for
real (AES, DES, 3DES, CAST, RC4, Blowfish; CBC/ECB; PKCS7), with Apple's
status codes. IB1 writes its save AES-256 CBC with padding and reads it
back without. A save written by the old stand-in is 8 bytes (version
4, 0xC0DEDBAD, no data) and IB1 crashes reading it (emulator
reproduces it); the Pixel's was renamed `SwordSave.bin.empty-from-old-build`
so the game starts a new save. Test switch `IOS_TRACE_MESSAGES=<regex>` logs matching
Objective-C messages ("-[Class sel]", 50 each, with the caller; 32-bit
games' messages come out as "32-bit message -[Class sel]"); on
Android through `debug.gamebridge.ios.env` (92 characters at most).

UIKit pictures (owner's choice, 2026-10-19, for every game): after a
restart IB1 shows only its UIKit StartButtonView, which we didn't draw,
so the screen stayed black. `fw/pictures.rs` walks the windows on the
main thread (at most 20 times a second), collects visible UIImageViews
placed through every parent (centre, transform, bounds origin), and
sends the list when it changes to `IosPicturesView` over the game and
the video, in the game's letterboxed area. A view playing a video covers
the pictures under it, as on iOS (IB1 puts its splash picture off-centre
under its movie view). Pictures take no touches. Emulator: restart from
a save shows the start button, a tap continues the save; a new game
shows the video, then the button, then the opening with nothing left
over; IB2 and IB3 send no pictures and run as before.

Sharper pictures (owner's choice, 2026-10-19, after comparing with a
fan-made Android rebuild of IB1, com.chair.infinityblade 1.0.12):
- Same texture sizes in both; the iPhone build stores PVRTC (431 at
  2 bits a pixel, 271 at 4) under DXT labels, the Android build ASTC 8x8 /
  6x6 at about the same bytes but much cleaner.
- Every game: textures get the chip's most sharpening at an angle (up to
  16x anisotropic; `sharpen` in fw/gl.rs; test switch IOS_SHARPENING=0).
  UE3 games with plain (unencrypted) packed settings read a copy with
  every texture group's LODBias above 0 set to 0 (fw/coalesced.rs,
  `settings_replacement` in fw/paths.rs; IOS_FULL_SIZE_TEXTURES=0). IB1:
  25 textures at 2048 instead of 18 in the castle scene. IB2/IB3 encrypt
  theirs, so only the sharpening applies there.
- `tools/merge-unreal-textures.py IPHONE.app ANDROID.apk OUT.app --name
  --id` makes a new copy with the Android ASTC levels written over the
  PVRTC ones in place (padded, no file changes size) and
  GameBridgeTextures.txt listing them (size, bytes, FNV-1a of the first
  4096 bytes, block); fw/gl.rs sends listed levels as ASTC. Left alone:
  bIsCompositingSource textures (the engine builds the player's gear from
  their PVRTC itself; merging them drew the gear flat or black), cube-map
  faces, lightmaps and shadow maps (their brightness comes with scale
  numbers stored in the level for the iPhone build's own maps; merged
  ones drew castle walls black on the Pixel), and any texture whose
  levels could be mistaken for unmerged ones.
  A 2D texture never mixes ASTC and other levels: it stops at the last
  matching level (TEXTURE_MAX_LEVEL). IB1 HD: 815 textures, 2795 levels,
  `Download/ios/InfinityBlade1HD.app` (bundle id
  com.chairentertainment.birthright.hd, own save and card); packed as
  ~/Downloads/Infinity Blade I - Community Patch v2.5 HD.ipa. Emulator:
  castle scene right (gear, lighting), 60 fps, stone path ~10% sharper.
  Test switch IOS_TRACE_TEXTURES=1 logs every level sent.

Later: Game Bridge takes `.ipa` files; Infinity Blade: Dungeons through
the 32-bit translator.
