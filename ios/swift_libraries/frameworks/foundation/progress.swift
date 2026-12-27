// How `Progress` objects and progress managers tell each other what changed.
//
// Used by: the open source `ProgressManager+Interop.swift`, for a `Progress` inside a manager and the other way around.
// Uses: key-value observing of `completedUnitCount` and `totalUnitCount`.
// Main parts, in order: the counts that are passed on, and the calls the open source part makes on `Progress`.

internal import Synchronization

/// The counts of a child before and after a change.
internal struct _NSProgressFractionTuple {
    struct Counts {
        var completed: Int64
        var total: Int64
    }

    var next: Counts
}

/// Watches one child for its parent, for as long as the child lives.
private final class ParentLink : NSObject, @unchecked Sendable {
    weak var parent: Progress?
    var observations: [NSKeyValueObservation] = []

    init(child: Progress, parent: Progress, portion: Int64) {
        self.parent = parent
        super.init()
        let tell: @Sendable (Progress) -> Void = { [weak self] child in
            guard let bridge = self?.parent as? NSProgressBridge else { return }
            let counts = _NSProgressFractionTuple.Counts(
                completed: child.completedUnitCount, total: child.totalUnitCount
            )
            bridge._updateChild(child, fraction: _NSProgressFractionTuple(next: counts), portion: portion)
        }
        observations = [
            child.observe(\.completedUnitCount) { child, _ in tell(child) },
            child.observe(\.totalUnitCount) { child, _ in tell(child) },
        ]
    }

    static let links = Mutex<[ObjectIdentifier : ParentLink]>([:])
}

extension Progress {
    /// The parent this progress was given to a manager with.
    internal func _parent() -> Progress? { ParentLink.links.withLock { $0[ObjectIdentifier(self)] }?.parent }

    internal func _setParent(_ parent: Progress, portion: Int64) {
        let link = ParentLink(child: self, parent: parent, portion: portion)
        ParentLink.links.withLock { links in
            links = links.filter { $0.value.parent != nil }
            links[ObjectIdentifier(self)] = link
        }
    }

    internal func _setCompletedUnitCount(_ completed: Int64, totalUnitCount total: Int64) {
        totalUnitCount = total
        completedUnitCount = completed
    }
}
