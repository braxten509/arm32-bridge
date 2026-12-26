// Gives objects without `@Published` properties one lasting publisher of their changes.
//
// Built into our Combine by `build_layers.sh`, which has OpenCombine's `objectWillChange` call it: OpenCombine makes
// a new publisher each time, so nobody would hear of what such an object sends. Uses Objective-C's side storage.
//
// Main parts, in order: `lastingPublisher`.

import ObjectiveC

nonisolated(unsafe) private var publisherKey: UInt8 = 0

func lastingPublisher(_ object: AnyObject) -> ObservableObjectPublisher {
    objc_sync_enter(object)
    defer { objc_sync_exit(object) }
    if let known = objc_getAssociatedObject(object, &publisherKey) as? ObservableObjectPublisher { return known }
    let made = ObservableObjectPublisher()
    objc_setAssociatedObject(object, &publisherKey, made, .OBJC_ASSOCIATION_RETAIN)
    return made
}
