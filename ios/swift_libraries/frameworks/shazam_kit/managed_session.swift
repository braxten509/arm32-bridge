// A session that listens with the microphone by itself and matches what it hears.
//
// Used by programs that ask "what is this sound" against a catalog of their own.
// Uses the record permission and an `AVAudioEngine` microphone tap, as an app would, and ShazamKit's
// generator and matching. Shazam's online catalog cannot be asked, so without a catalog of the
// program's nothing is recorded; neither is it without the player's permission.
//
// Main parts, in order: the session and its state, the answers, starting and stopping, one recording.

import AVFAudio
import Foundation
import Observation

public final class SHManagedSession: @unchecked Sendable {
    @frozen public enum State: Sendable {
        case idle
        case prerecording
        case matching
    }

    private let registrar = ObservationRegistrar()
    private let session: SHSession
    private let lock = NSLock()
    private var recording: ManagedRecording?
    // Goes up with every `cancel`, so that what was asked before it starts nothing afterwards.
    private var run = 0
    // Whether `results` wants the microphone until called off.
    private var isListening = false
    @MainActor private var current = State.idle

    @MainActor public final var state: State {
        registrar.access(self, keyPath: \.state)
        return current
    }

    public init() {
        session = SHSession()
    }

    public init(catalog: SHCatalog) {
        session = SHSession(catalog: catalog)
    }

    deinit {
        stopRecording()
        SessionListener.of(session).finish()
    }

    private var hasCatalog: Bool { return session.catalog is SHCustomCatalog }

    @MainActor private func move(to state: State) {
        registrar.withMutation(of: self, keyPath: \.state) { current = state }
    }

    public final func prepare() async {
        let asked = currentRun()
        guard hasCatalog, await mayRecord(), startRecording(asked) != nil else { return }
        await move(to: .prerecording)
    }

    public final func cancel() {
        lock.lock()
        run += 1
        isListening = false
        lock.unlock()
        stopRecording()
        SessionListener.of(session).finish()
        Task { @MainActor in self.move(to: .idle) }
    }

    public final func result() async -> SHSession.Result {
        let nothing = SHSignatureGenerator().signature()
        // `SHErrorCodeMatchAttemptFailed`.
        let failed = NSError(domain: SHErrorDomain, code: 202)
        guard hasCatalog else { return .error(failed, nothing) }
        let asked = currentRun()
        var answers = SessionListener.of(session).answers().makeAsyncIterator()
        guard await mayRecord(), let recording = startRecording(asked) else { return .error(failed, nothing) }
        recording.countAnew()
        await move(to: .matching)
        var last: SHSession.Result = .error(CancellationError(), nothing)
        let longest = session.catalog.maximumQuerySignatureDuration
        while let answer = await answers.next() {
            // A late answer to an earlier recording is not this one's.
            guard recording.wasAsked(answer) else { continue }
            last = answer
            if case .noMatch = answer, recording.heardSoFar() < longest { continue }
            break
        }
        if !wantsListening() {
            stopRecording()
            await move(to: .idle)
        }
        return last
    }

    public final var results: SHSession.Results {
        return SHSession.Results(listener: SessionListener.of(session)) { [weak self] in
            Task { await self?.listenOn() }
        }
    }

    // Records until called off; every answer goes to the results' readers.
    private func listenOn() async {
        let asked = currentRun()
        guard hasCatalog, await mayRecord(), startRecording(asked, toListen: true) != nil else {
            SessionListener.of(session).finish()
            return
        }
        await move(to: .matching)
    }

    private func mayRecord() async -> Bool {
        return await withCheckedContinuation { continuation in
            askForMicrophone { continuation.resume(returning: $0) }
        }
    }

    private func currentRun() -> Int {
        lock.lock()
        defer { lock.unlock() }
        return run
    }

    private func wantsListening() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return isListening
    }

    // The recording under way, or a new one; `nil` if canceled meanwhile or the microphone won't start.
    private func startRecording(_ asked: Int, toListen: Bool = false) -> ManagedRecording? {
        lock.lock()
        defer { lock.unlock() }
        guard asked == run else { return nil }
        if recording == nil { recording = ManagedRecording(session) }
        if recording != nil && toListen { isListening = true }
        return recording
    }

    private func stopRecording() {
        lock.lock()
        let old = recording
        recording = nil
        lock.unlock()
        old?.stop()
    }
}

extension SHManagedSession.State: Equatable, Hashable, BitwiseCopyable {}

extension SHManagedSession: Observable {}

// One use of the microphone: the engine, and the sound gathered for the next question to the catalog.
private final class ManagedRecording: @unchecked Sendable {
    private let engine = AVAudioEngine()
    private let session: SHSession
    // The audio session as it was, to be put back.
    private let before: (AVAudioSession.Category, AVAudioSession.Mode, AVAudioSession.CategoryOptions)?
    private let lock = NSLock()
    private var generator = SHSignatureGenerator()
    private var gathered: TimeInterval = 0
    private var sinceAsking: TimeInterval = 0
    private var heard: TimeInterval = 0
    private var questions: [SHSignature] = []

    init?(_ session: SHSession) {
        self.session = session
        let audio = AVAudioSession.sharedInstance()
        if audio.category == .playAndRecord || audio.category == .record {
            before = nil
        } else {
            before = (audio.category, audio.mode, audio.categoryOptions)
            try? audio.setCategory(.playAndRecord, mode: .default, options: [.mixWithOthers])
        }
        try? audio.setActive(true)
        let input = engine.inputNode
        guard input.outputFormat(forBus: 0).sampleRate > 0 else {
            giveBack()
            return nil
        }
        input.installTap(onBus: 0, bufferSize: 8192, format: nil) { [weak self] buffer, _ in
            self?.take(buffer)
        }
        do {
            try engine.start()
        } catch {
            input.removeTap(onBus: 0)
            giveBack()
            return nil
        }
    }

    func stop() {
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        giveBack()
    }

    private func giveBack() {
        guard case let (category, mode, options)? = before else { return }
        try? AVAudioSession.sharedInstance().setCategory(category, mode: mode, options: options)
    }

    // Asks the catalog about once a second, and starts over at the longest sound it takes.
    private func take(_ buffer: AVAudioPCMBuffer) {
        let seconds = Double(buffer.frameLength) / buffer.format.sampleRate
        let longest = max(session.catalog.maximumQuerySignatureDuration, 1)
        lock.lock()
        heard += seconds
        guard (try? generator.append(buffer, at: nil)) != nil else {
            lock.unlock()
            return
        }
        gathered += seconds
        sinceAsking += seconds
        var question: SHSignature?
        if sinceAsking >= 1 || gathered >= longest {
            let made = generator.signature()
            questions = Array(questions.suffix(15)) + [made]
            question = made
            sinceAsking = 0
            if gathered >= longest {
                generator = SHSignatureGenerator()
                gathered = 0
            }
        }
        lock.unlock()
        if let question { session.match(question) }
    }

    func countAnew() {
        lock.lock()
        heard = 0
        lock.unlock()
    }

    func heardSoFar() -> TimeInterval {
        lock.lock()
        defer { lock.unlock() }
        return heard
    }

    func wasAsked(_ answer: SHSession.Result) -> Bool {
        let about: SHSignature
        switch answer {
        case .match(let match): about = match.querySignature
        case .noMatch(let signature): about = signature
        case .error(_, let signature): about = signature
        }
        lock.lock()
        defer { lock.unlock() }
        return questions.contains { $0 === about }
    }
}

// A plain function, so that the block is not made inside an `async` one.
private func askForMicrophone(_ done: @escaping (Bool) -> Void) {
    AVAudioApplication.requestRecordPermission { granted in done(granted) }
}
