// Supplies the Swift concurrency conformances for audio objects.
//
// Used by games that pass these objects between tasks.
// Uses the Objective-C audio classes.
//
// Main parts, in order: formats, converters, players, files, and recorders.

@_exported import AVFAudio

extension AVAudioFormat: @unchecked Sendable {}
extension AVAudioConverter: @unchecked Sendable {}
extension AVAudioPlayer: @unchecked Sendable {}
extension AVMIDIPlayer: @unchecked Sendable {}
extension AVAudioFile: @unchecked Sendable {}
extension AVAudioRecorder: @unchecked Sendable {}
