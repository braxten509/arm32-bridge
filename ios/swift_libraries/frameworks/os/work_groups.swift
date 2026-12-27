// Gives Swift access to work group membership and shared arenas.
//
// Used by audio and other games that schedule groups of threads.
// Uses the system work group calls for membership and deadlines.
//
// Main parts, in order: membership, shared arenas, and repeating work.

@_exported import os.workgroup

extension WorkGroup {
    public struct JoinToken {
        fileprivate let value: __os_workgroup_join_token_opaque_s
    }

    public typealias Index = UInt32

    public func copy(name: String? = nil) -> WorkGroup? {
        guard let name else { return __os_workgroup_create_with_workgroup(nil, self) }
        return name.withCString { __os_workgroup_create_with_workgroup($0, self) }
    }

    public func join() -> JoinToken {
        var value = __os_workgroup_join_token_opaque_s()
        let status = __os_workgroup_join(self, &value)
        precondition(status == 0, "Could not join work group")
        return JoinToken(value: value)
    }

    public func leave(token: JoinToken) {
        var value = token.value
        __os_workgroup_leave(self, &value)
    }

    public func cancel() { __os_workgroup_cancel(self) }
    public var isCancelled: Bool { __os_workgroup_testcancel(self) }
    public var maxParallelThreads: Int { Int(__os_workgroup_max_parallel_threads(self, nil)) }

    public func setWorkingArena(
        arena: UnsafeMutableRawPointer?, max_workers: UInt32,
        destruct: @convention(c) (UnsafeMutableRawPointer?) -> Void
    ) {
        let status = __os_workgroup_set_working_arena(self, arena, max_workers, destruct)
        precondition(status == 0, "Could not set work group arena")
    }

    public var workingArena: (UnsafeMutableRawPointer?, Index) {
        var index: Index = 0
        let arena = __os_workgroup_get_working_arena(self, &index)
        return (arena, index)
    }
}

extension WorkGroup: Repeatable {
    public func start(at timestamp: UInt64, deadline: UInt64) {
        let status = startWorkInterval(workGroupReference, timestamp, deadline, nil)
        precondition(status == 0, "Could not start work interval")
    }

    public func updateDeadline(deadline: UInt64) {
        let status = updateWorkInterval(workGroupReference, deadline, nil)
        precondition(status == 0, "Could not update work interval deadline")
    }

    public func finish() {
        let status = finishWorkInterval(workGroupReference, nil)
        precondition(status == 0, "Could not finish work interval")
    }

    private var workGroupReference: UnsafeRawPointer {
        UnsafeRawPointer(Unmanaged.passUnretained(self).toOpaque())
    }
}

extension WorkGroupParallel {
    public convenience init?(name: String? = nil) {
        if let name {
            self.init(__name: name, attr: nil)
        } else {
            self.init(__name: nil, attr: nil)
        }
    }
}

@_silgen_name("os_workgroup_interval_start")
private func startWorkInterval(
    _ group: UnsafeRawPointer, _ timestamp: UInt64, _ deadline: UInt64, _ data: UnsafeRawPointer?
) -> Int32

@_silgen_name("os_workgroup_interval_update")
private func updateWorkInterval(_ group: UnsafeRawPointer, _ deadline: UInt64, _ data: UnsafeRawPointer?) -> Int32

@_silgen_name("os_workgroup_interval_finish")
private func finishWorkInterval(_ group: UnsafeRawPointer, _ data: UnsafeRawPointer?) -> Int32
