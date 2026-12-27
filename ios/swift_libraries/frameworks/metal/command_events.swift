// Lets Swift tasks wait for Metal command buffers and shared events.
//
// Used by games that coordinate work on the CPU and GPU.
// Uses Metal's command handlers and shared event listeners.
//
// Main parts, in order: command scheduling, command completion, and shared event values.

@_exported import Metal

extension MTLCommandBuffer {
    public func scheduled() async {
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            addScheduledHandler { _ in continuation.resume() }
        }
    }

    public func completed() async {
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            addCompletedHandler { _ in continuation.resume() }
        }
    }
}

extension MTLSharedEvent {
    public func valueSignaled(_ value: UInt64) async {
        if signaledValue >= value { return }
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            let listener = MTLSharedEventListener()
            notify(listener, atValue: value) { [listener] _, _ in
                withExtendedLifetime(listener) { continuation.resume() }
            }
        }
    }
}
