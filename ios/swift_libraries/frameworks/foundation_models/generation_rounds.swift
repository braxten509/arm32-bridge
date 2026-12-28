// One turn of a model: its events gathered into transcript entries and tool calls.
//
// Used by the session's request loop.
// Uses executor events and transcript entries.
//
// Main parts, in order: texts kept by segment, then the round that applies each event.

import Foundation

/// Text kept segment by segment, in the order the segments began.
struct SegmentTexts {
    private var order: [String] = []
    private var texts: [String: String] = [:]

    mutating func change(_ segment: String?, _ text: String, replacing: Bool) {
        let name = segment ?? order.last ?? UUID().uuidString
        if texts[name] == nil {
            order.append(name)
        }
        texts[name] = replacing ? text : (texts[name] ?? "") + text
    }

    var segments: [Transcript.Segment] {
        order.map { .text(Transcript.TextSegment(id: $0, content: texts[$0] ?? "")) }
    }

    var joined: String {
        order.map { texts[$0] ?? "" }.joined()
    }

    var isEmpty: Bool {
        order.isEmpty
    }
}

private struct PendingCall {
    var id: String
    var name: String
    var arguments = ""
    var metadata: [String: GeneratedContent] = [:]
}

struct GenerationRound {
    private(set) var entries: [Transcript.Entry] = []
    private(set) var calls: [Transcript.ToolCall] = []
    private(set) var response: Transcript.Response?
    private(set) var usage = LanguageModelSession.Usage.none

    private var answerID: String?
    private var answer = SegmentTexts()
    private var attachments: [Transcript.AttachmentSegment] = []
    private var answerMetadata: [String: GeneratedContent] = [:]
    private var reasoningID: String?
    private var reasoning = SegmentTexts()
    private var signature: Data?
    private var reasoningMetadata: [String: GeneratedContent] = [:]
    private var callsID: String?
    private var pending: [PendingCall] = []

    var text: String {
        answer.joined
    }

    /// Takes one event in. True when the answer's words changed.
    mutating func apply(_ event: LanguageModelExecutorGenerationChannel.Event) -> Bool {
        switch event.kind {
        case .response(let part):
            answerID = part.entryID ?? answerID
            switch part.action.kind {
            case .append(let fragment):
                answer.change(fragment.segmentID, fragment.content, replacing: false)
                return true
            case .replace(let fragment):
                answer.change(fragment.segmentID, fragment.content, replacing: true)
                return true
            case .addAttachment(let segment): attachments.append(segment)
            case .removeAttachment(let id): attachments.removeAll { $0.id == id }
            case .metadata(let values): answerMetadata.merge(values.values) { _, newer in newer }
            case .usage(let used): usage = used.counted
            }
        case .reasoning(let part):
            reasoningID = part.entryID ?? reasoningID
            switch part.action.kind {
            case .append(let fragment): reasoning.change(fragment.segmentID, fragment.content, replacing: false)
            case .replace(let fragment): reasoning.change(fragment.segmentID, fragment.content, replacing: true)
            case .signature(let signed): signature = signed.signature
            case .metadata(let values): reasoningMetadata.merge(values.values) { _, newer in newer }
            case .usage(let used): usage = used.counted
            }
        case .toolCalls(let part):
            callsID = part.entryID ?? callsID
            switch part.action.kind {
            case .call(let call): change(call)
            case .remove(let id): pending.removeAll { $0.id == id }
            case .metadata: break
            case .usage(let used): usage = used.counted
            }
        case .data(let part):
            let update = part.action.update
            let entry = Transcript.DataEntry(
                id: part.entryID ?? UUID().uuidString, contentType: update.contentType, content: update.content,
                metadata: update.metadata)
            entries.removeAll { $0.id == entry.id }
            entries.append(.data(entry))
        }
        return false
    }

    private mutating func change(_ call: LanguageModelExecutorGenerationChannel.ToolCalls.ToolCall) {
        if !pending.contains(where: { $0.id == call.id }) {
            pending.append(PendingCall(id: call.id, name: call.name))
        }
        guard let index = pending.firstIndex(where: { $0.id == call.id }) else { return }
        pending[index].name = call.name
        switch call.action.kind {
        case .append(let fragment): pending[index].arguments += fragment.content
        case .metadata(let values): pending[index].metadata.merge(values.values) { _, newer in newer }
        }
    }

    /// Makes the entries of the finished turn: reasoning first, then tool calls or the answer.
    mutating func close() {
        if !reasoning.isEmpty || signature != nil {
            var metadata: [String: any ConvertibleToGeneratedContent] = [:]
            for (key, value) in reasoningMetadata {
                metadata[key] = value
            }
            entries.append(
                .reasoning(
                    Transcript.Reasoning(
                        id: reasoningID ?? UUID().uuidString, metadata: metadata, segments: reasoning.segments,
                        signature: signature)))
        }
        calls = pending.map { call in
            let arguments = (try? GeneratedContent(json: call.arguments.isEmpty ? "{}" : call.arguments))
                ?? GeneratedContent(kind: .string(call.arguments))
            var made = Transcript.ToolCall(id: call.id, toolName: call.name, arguments: arguments)
            made.metadata = call.metadata
            return made
        }
        if !calls.isEmpty {
            entries.append(.toolCalls(Transcript.ToolCalls(id: callsID ?? UUID().uuidString, calls)))
            return
        }
        var metadata: [String: any ConvertibleToGeneratedContent] = [:]
        for (key, value) in answerMetadata {
            metadata[key] = value
        }
        let segments = answer.segments + attachments.map { Transcript.Segment.attachment($0) }
        let made = Transcript.Response(id: answerID ?? UUID().uuidString, metadata: metadata, segments: segments)
        response = made
        entries.append(.response(made))
    }
}
