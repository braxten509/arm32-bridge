// Joins several publishers into one subscription, for the parts of Combine that OpenCombine lacks.
//
// Used by `merge.swift.gyb` and `combine_latest.swift.gyb`. Uses OpenCombine's locks and `AnySubscriber`.
//
// Main parts, in order: `JoinedSubscription`, what both share; `MergedSubscription`, which passes
// every value on; and `LatestSubscription`, which passes on the newest value of each source together.

/// The sources' subscriptions, the demand still open and the way down, behind one lock.
internal class JoinedSubscription<Downstream: Subscriber>: Subscription, CustomStringConvertible {
    fileprivate let lock = UnfairLock.allocate()
    fileprivate let downstreamLock = UnfairRecursiveLock.allocate()
    fileprivate var downstream: Downstream?
    fileprivate var sources: [Subscription?]
    fileprivate var unfinished: Int
    fileprivate var demand = Subscribers.Demand.none

    fileprivate init(downstream: Downstream, count: Int) {
        self.downstream = downstream
        sources = Array(repeating: nil, count: count)
        unfinished = count
    }

    deinit {
        lock.deallocate()
        downstreamLock.deallocate()
    }

    /// What a source is asked for as soon as it answers.
    fileprivate func firstDemand() -> Subscribers.Demand { return demand }

    final func received(_ subscription: Subscription, from index: Int) {
        lock.lock()
        guard downstream != nil, sources[index] == nil else {
            lock.unlock()
            subscription.cancel()
            return
        }
        sources[index] = subscription
        let wanted = firstDemand()
        lock.unlock()
        if wanted > 0 { subscription.request(wanted) }
    }

    /// Hands a value down and adds what is asked for in return.
    fileprivate final func send(_ value: Downstream.Input, to downstream: Downstream) -> Subscribers.Demand {
        downstreamLock.lock()
        let more = downstream.receive(value)
        downstreamLock.unlock()
        return more
    }

    /// Ends everything; the first caller gets the subscriber to tell.
    fileprivate final func end() -> Downstream? {
        lock.lock()
        let last = downstream.take()
        let open = sources
        sources = Array(repeating: nil, count: open.count)
        lock.unlock()
        for source in open { source?.cancel() }
        return last
    }

    fileprivate final func finish(_ completion: Subscribers.Completion<Downstream.Failure>) {
        guard let last = end() else { return }
        downstreamLock.lock()
        last.receive(completion: completion)
        downstreamLock.unlock()
    }

    /// True when values are still held back, so the end must wait.
    fileprivate func holdsValues() -> Bool { return false }

    final func completed(_ completion: Subscribers.Completion<Downstream.Failure>, from index: Int) {
        if case .failure = completion { return finish(completion) }
        lock.lock()
        sources[index] = nil
        unfinished -= 1
        let done = unfinished == 0 && !holdsValues()
        lock.unlock()
        if done { finish(.finished) }
    }

    func request(_ demand: Subscribers.Demand) {}

    final func cancel() { _ = end() }

    var description: String { return "Join" }
}

/// Passes every source's values on. While fewer are wanted than come, one is held for each source.
internal final class MergedSubscription<Downstream: Subscriber>: JoinedSubscription<Downstream> {
    private var held: [Downstream.Input?]

    override init(downstream: Downstream, count: Int) {
        held = Array(repeating: nil, count: count)
        super.init(downstream: downstream, count: count)
    }

    func add<Source: Publisher>(_ source: Source, at index: Int)
        where Source.Output == Downstream.Input, Source.Failure == Downstream.Failure
    {
        source.subscribe(AnySubscriber(
            receiveSubscription: { self.received($0, from: index) },
            receiveValue: { self.receive($0, from: index) },
            receiveCompletion: { self.completed($0, from: index) }))
    }

    override fileprivate func firstDemand() -> Subscribers.Demand {
        return demand == .unlimited ? .unlimited : .max(1)
    }

    override fileprivate func holdsValues() -> Bool {
        return held.contains { $0 != nil }
    }

    private func receive(_ value: Downstream.Input, from index: Int) -> Subscribers.Demand {
        lock.lock()
        guard let downstream = self.downstream else {
            lock.unlock()
            return .none
        }
        if demand == .none {
            held[index] = value
            lock.unlock()
            return .none
        }
        let unlimited = demand == .unlimited
        demand -= 1
        lock.unlock()
        let more = send(value, to: downstream)
        if more > 0 { request(more) }
        return unlimited ? .none : .max(1)
    }

    /// The next held value that may go down now, with its source's place.
    private func nextHeld() -> (value: Downstream.Input, index: Int, downstream: Downstream)? {
        lock.lock()
        defer { lock.unlock() }
        guard demand > 0, let downstream = self.downstream,
              let index = held.firstIndex(where: { $0 != nil }), let value = held[index]
        else { return nil }
        held[index] = nil
        demand -= 1
        return (value, index, downstream)
    }

    override func request(_ demand: Subscribers.Demand) {
        lock.lock()
        let becomesUnlimited = self.demand != .unlimited && demand == .unlimited
        self.demand += demand
        let open = sources
        lock.unlock()
        while let next = nextHeld() {
            let more = send(next.value, to: next.downstream)
            lock.lock()
            self.demand += more
            let source = sources[next.index]
            lock.unlock()
            source?.request(.max(1))
        }
        if becomesUnlimited {
            for source in open { source?.request(.unlimited) }
        }
        lock.lock()
        let done = unfinished == 0 && !holdsValues()
        lock.unlock()
        if done { finish(.finished) }
    }

    override var description: String { return "Merge" }
}

/// Passes on the newest value of every source together, once each has sent one.
internal final class LatestSubscription<Downstream: Subscriber>: JoinedSubscription<Downstream> {
    private var latest: [Any?]
    private let together: ([Any?]) -> Downstream.Input

    init(downstream: Downstream, count: Int, together: @escaping ([Any?]) -> Downstream.Input) {
        latest = Array(repeating: nil, count: count)
        self.together = together
        super.init(downstream: downstream, count: count)
    }

    func add<Source: Publisher>(_ source: Source, at index: Int) where Source.Failure == Downstream.Failure {
        source.subscribe(AnySubscriber(
            receiveSubscription: { self.received($0, from: index) },
            receiveValue: { self.receive($0, from: index) },
            receiveCompletion: { self.completed($0, from: index) }))
    }

    private func receive(_ value: Any, from index: Int) -> Subscribers.Demand {
        lock.lock()
        guard let downstream = self.downstream else {
            lock.unlock()
            return .none
        }
        latest[index] = .some(value)
        guard demand > 0, !latest.contains(where: { $0 == nil }) else {
            // Nothing went down for it, so this source still owes one.
            lock.unlock()
            return .max(1)
        }
        demand -= 1
        let values = latest
        lock.unlock()
        let more = send(together(values), to: downstream)
        if more > 0 { request(more) }
        return .none
    }

    override func request(_ demand: Subscribers.Demand) {
        lock.lock()
        self.demand += demand
        let open = sources
        lock.unlock()
        for source in open { source?.request(demand) }
    }

    override var description: String { return "CombineLatest" }
}
