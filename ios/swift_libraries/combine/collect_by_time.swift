// `Publishers.CollectByTime`: hands values down in lists, one list for each stretch of time.
//
// Built into our Combine by `build_layers.sh`, as OpenCombine lacks it. Uses OpenCombine's locks,
// schedulers and `AnySubscriber`.
//
// Main parts, in order: the ways to group, the publisher, `collect`, and `TimedLists`, which does the work.

extension Publishers {
    public enum TimeGroupingStrategy<Context: Scheduler> {
        case byTime(Context, Context.SchedulerTimeType.Stride)
        case byTimeOrCount(Context, Context.SchedulerTimeType.Stride, Int)
    }

    public struct CollectByTime<Upstream: Publisher, Context: Scheduler>: Publisher {
        public typealias Output = [Upstream.Output]
        public typealias Failure = Upstream.Failure

        public let upstream: Upstream
        public let strategy: TimeGroupingStrategy<Context>
        public let options: Context.SchedulerOptions?

        public init(upstream: Upstream, strategy: TimeGroupingStrategy<Context>, options: Context.SchedulerOptions?) {
            self.upstream = upstream
            self.strategy = strategy
            self.options = options
        }

        public func receive<Downstream: Subscriber>(subscriber: Downstream)
            where Downstream.Failure == Failure, Downstream.Input == Output
        {
            let inner = TimedLists<Upstream.Output, Downstream>(downstream: subscriber)
            switch strategy {
            case .byTime(let context, let stride):
                inner.start(context, stride, options)
            case .byTimeOrCount(let context, let stride, let count):
                inner.most = count
                inner.start(context, stride, options)
            }
            upstream.subscribe(AnySubscriber(
                receiveSubscription: { inner.received($0) },
                receiveValue: { inner.receive($0) },
                receiveCompletion: { inner.completed($0) }))
        }
    }
}

extension Publisher {
    public func collect<Context: Scheduler>(
        _ strategy: Publishers.TimeGroupingStrategy<Context>, options: Context.SchedulerOptions? = nil
    ) -> Publishers.CollectByTime<Self, Context> {
        return .init(upstream: self, strategy: strategy, options: options)
    }
}

/// Holds the values since the last list went down. A list nobody asked for yet keeps growing.
private final class TimedLists<Value, Downstream: Subscriber>: Subscription where Downstream.Input == [Value] {
    private let lock = UnfairLock.allocate()
    private let downstreamLock = UnfairRecursiveLock.allocate()
    private var downstream: Downstream?
    private var source: Subscription?
    private var timer: Cancellable?
    private var values: [Value] = []
    private var demand = Subscribers.Demand.none
    var most = Int.max

    init(downstream: Downstream) {
        self.downstream = downstream
    }

    deinit {
        lock.deallocate()
        downstreamLock.deallocate()
    }

    func start<Context: Scheduler>(
        _ context: Context, _ stride: Context.SchedulerTimeType.Stride, _ options: Context.SchedulerOptions?
    ) {
        timer = context.schedule(
            after: context.now.advanced(by: stride), interval: stride,
            tolerance: context.minimumTolerance, options: options
        ) { [weak self] in self?.send(ifAtLeast: 1) }
    }

    func received(_ subscription: Subscription) {
        lock.lock()
        guard let downstream = self.downstream, source == nil else {
            lock.unlock()
            subscription.cancel()
            return
        }
        source = subscription
        lock.unlock()
        downstream.receive(subscription: self)
        subscription.request(.unlimited)
    }

    func receive(_ value: Value) -> Subscribers.Demand {
        lock.lock()
        values.append(value)
        lock.unlock()
        send(ifAtLeast: most)
        return .none
    }

    private func send(ifAtLeast count: Int) {
        lock.lock()
        guard let downstream = self.downstream, demand > 0, values.count >= count else {
            lock.unlock()
            return
        }
        demand -= 1
        let list = values.take()
        lock.unlock()
        downstreamLock.lock()
        let more = downstream.receive(list)
        downstreamLock.unlock()
        request(more)
    }

    func completed(_ completion: Subscribers.Completion<Downstream.Failure>) {
        lock.lock()
        let last = downstream.take()
        let list = values.take()
        lock.unlock()
        timer?.cancel()
        downstreamLock.lock()
        if case .finished = completion, !list.isEmpty { _ = last?.receive(list) }
        last?.receive(completion: completion)
        downstreamLock.unlock()
    }

    func request(_ demand: Subscribers.Demand) {
        lock.lock()
        self.demand += demand
        lock.unlock()
    }

    func cancel() {
        lock.lock()
        downstream = nil
        let open = source.take()
        lock.unlock()
        timer?.cancel()
        open?.cancel()
    }
}
