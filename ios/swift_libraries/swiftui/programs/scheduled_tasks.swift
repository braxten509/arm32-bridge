// Runs a scene's work when the system starts a refresh or a processing task.
//
// Used by the scene modifier `backgroundTask`, for app refresh and processing names.
// Uses the task scheduler of the system, reached by its class name.
//
// Main parts, in order: the two kinds of task, and the registration with the scheduler.

import Foundation

extension BackgroundTask {
    /// Work the system starts to keep an app's content fresh.
    ///
    /// The name is the one the app asks the scheduler to run.
    public static func appRefresh(_ identifier: String) -> BackgroundTask<Void, Void> {
        return BackgroundTask<Void, Void>(request: { _ in nil }, scheduled: (identifier, {}))
    }

    public static func processingTask(_ identifier: String) -> BackgroundTask<Void, Void> {
        return BackgroundTask<Void, Void>(request: { _ in nil }, scheduled: (identifier, {}))
    }
}

@objc private protocol SchedulerCalls {
    @objc(registerForTaskWithIdentifier:usingQueue:launchHandler:)
    func register(_ name: NSString, on queue: AnyObject?, launch: @escaping @convention(block) (AnyObject) -> Void)
        -> Bool
}

@objc private protocol ScheduledTaskCalls {
    @objc(setTaskCompletedWithSuccess:)
    func complete(_ success: Bool)
}

/// The newest work for each name. The system takes one registration per name, so it asks here when a task starts.
private var scheduledWork: [String: (@escaping () -> Void) -> Void] = [:]

func keepScheduledTask(_ name: String, _ work: @escaping (_ finished: @escaping () -> Void) -> Void) {
    let isKnown = scheduledWork[name] != nil
    scheduledWork[name] = work
    guard !isKnown, let kind = NSClassFromString("BGTaskScheduler"),
        let scheduler = (kind as AnyObject).perform(NSSelectorFromString("sharedScheduler"))?.takeUnretainedValue()
    else { return }
    // No queue was asked for, so the system may call from any thread.
    let launch: @convention(block) (AnyObject) -> Void = { task in
        DispatchQueue.main.async {
            let finish = { unsafeBitCast(task, to: ScheduledTaskCalls.self).complete(true) }
            guard let work = scheduledWork[name] else { return finish() }
            work(finish)
        }
    }
    _ = unsafeBitCast(scheduler, to: SchedulerCalls.self).register(name as NSString, on: nil, launch: launch)
}
