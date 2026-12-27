// Gives callers temporary access to the audio handles owned by nodes and engines.
//
// Used by games that call AudioToolbox from an audio graph.
// Uses AVFAudio's Objective-C properties.
//
// Main parts, in order: audio unit objects, audio unit handles, and music sequences.

@_exported import AVFAudio
import AudioToolbox

extension AVAudioNode {
    @export(implementation) public var auAudioUnit: AUAudioUnit { __auAudioUnit }

    public func withAUAudioUnit<Result, Failure>(
        _ body: (borrowing AUAudioUnit) throws(Failure) -> Result
    ) throws(Failure) -> Result where Failure: Error {
        try body(auAudioUnit)
    }
}

extension AVAudioIONode {
    @export(implementation) public var audioUnit: AudioUnit? { __audioUnit }

    public func withAudioUnit<Result, Failure>(
        _ body: (borrowing AudioUnit?) throws(Failure) -> Result
    ) throws(Failure) -> Result where Failure: Error {
        try body(audioUnit)
    }
}

extension AVAudioUnit {
    @export(implementation) public var audioUnit: AudioUnit { __audioUnit }

    public func withAudioUnit<Result, Failure>(
        _ body: (borrowing AudioUnit) throws(Failure) -> Result
    ) throws(Failure) -> Result where Failure: Error {
        try body(audioUnit)
    }
}

extension AVAudioEngine {
    @export(implementation) public var musicSequence: MusicSequence? {
        get { __musicSequence }
        set { __musicSequence = newValue }
    }

    public func withMusicSequence<Result, Failure>(
        _ body: (borrowing MusicSequence?) throws(Failure) -> Result
    ) throws(Failure) -> Result where Failure: Error {
        try body(musicSequence)
    }
}
