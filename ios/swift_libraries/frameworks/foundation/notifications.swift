// Notifications as a stream to wait on.
//
// Used by: programs (`for await note in center.notifications(named:)`). Uses: `NotificationCenter`'s observers.
// Main parts, in order: `notifications(named:object:)`, `Notifications`, and the box that keeps notes until they are
// asked for.

extension NotificationCenter {
    /// The notifications with a name, from now on. Notes that nobody asked for yet are kept, the newest ones first to
    /// stay.
    public func notifications(named name: Notification.Name, object: AnyObject? = nil) -> Notifications {
        Notifications(self, name, object)
    }

    public final class Notifications : AsyncSequence, Sendable {
        public typealias Element = Notification
        public typealias AsyncIterator = Iterator

        private let box: NoteBox

        init(_ center: NotificationCenter, _ name: Notification.Name, _ object: AnyObject?) {
            box = NoteBox(center, name, object)
        }

        public struct Iterator : AsyncIteratorProtocol {
            public typealias Element = Notification
            let box: NoteBox

            public func next() async -> Notification? { await box.next() }
        }

        public __consuming func makeAsyncIterator() -> Iterator { Iterator(box: box) }
    }
}

/// Holds the notes that came and the work that waits for one.
final class NoteBox : @unchecked Sendable {
    /// How many unread notes are kept.
    private static let most = 7

    private let lock = NSLock()
    private let center: NotificationCenter
    private var observer: (any NSObjectProtocol)?
    private var notes: [Notification] = []
    private var waiting: [(number: Int, work: CheckedContinuation<Notification?, Never>)] = []
    private var count = 0

    init(_ center: NotificationCenter, _ name: Notification.Name, _ object: AnyObject?) {
        self.center = center
        observer = center.addObserver(forName: name, object: object, queue: nil) { [weak self] note in self?.add(note) }
    }

    deinit { if let observer { center.removeObserver(observer) } }

    private func add(_ note: Notification) {
        lock.lock()
        let first = waiting.isEmpty ? nil : waiting.removeFirst()
        if first == nil {
            notes.append(note)
            if notes.count > Self.most { notes.removeFirst() }
        }
        lock.unlock()
        nonisolated(unsafe) let note = note
        first?.work.resume(returning: note)
    }

    func next() async -> Notification? {
        let number = newNumber()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { work in
                lock.lock()
                if !notes.isEmpty {
                    nonisolated(unsafe) let note = notes.removeFirst()
                    lock.unlock()
                    work.resume(returning: note)
                } else if Task.isCancelled {
                    lock.unlock()
                    work.resume(returning: nil)
                } else {
                    waiting.append((number, work))
                    lock.unlock()
                }
            }
        } onCancel: {
            lock.lock()
            let index = waiting.firstIndex { $0.number == number }
            let stopped = index.map { waiting.remove(at: $0) }
            lock.unlock()
            stopped?.work.resume(returning: nil)
        }
    }

    private func newNumber() -> Int {
        lock.lock()
        defer { lock.unlock() }
        count += 1
        return count
    }
}
