// The framer protocol: a game's own message format, run by the framework on top of a stream.
//
// Used by games that cut their network streams into messages of their own.
// Uses the nw_framer calls.
//
// Main parts, in order: the definition, options and messages, the running instance, the game's protocol.

import Dispatch
import Foundation
@_exported import Network

private let framerStateKey = KeptKey()

public class NWProtocolFramer: NWProtocol {
    public class Definition: NWProtocolDefinition {
        public init(implementation: any NWProtocolFramerImplementation.Type) {
            let label = implementation.label
            let definition = nw_framer_create_definition(label, 0) { framer in
                let instance = Instance(framer)
                let worker = implementation.init(framer: instance)
                nw_framer_set_input_handler(framer) { _ in worker.handleInput(framer: instance) }
                nw_framer_set_output_handler(framer) { _, message, length, complete in
                    worker.handleOutput(
                        framer: instance, message: Message(message), messageLength: length, isComplete: complete
                    )
                }
                nw_framer_set_wakeup_handler(framer) { _ in worker.wakeup(framer: instance) }
                nw_framer_set_stop_handler(framer) { _ in worker.stop(framer: instance) }
                nw_framer_set_cleanup_handler(framer) { _ in worker.cleanup(framer: instance) }
                let result = worker.start(framer: instance)
                return result == .ready ? nw_framer_start_result_ready : nw_framer_start_result_will_mark_ready
            }
            super.init(definition, label)
        }
    }

    public class Options: NWProtocolOptions {
        public init(definition: Definition) {
            super.init(nw_framer_create_options(definition.nw))
        }

        override internal init(_ nw: nw_protocol_options_t) {
            super.init(nw)
        }

        public subscript(key: String) -> Any? {
            get {
                let values: [String: Any] = keptValue(self, framerStateKey.pointer, otherwise: [:])
                return values[key]
            }
            set(value) {
                var values: [String: Any] = keptValue(self, framerStateKey.pointer, otherwise: [:])
                values[key] = value
                keepValue(self, framerStateKey.pointer, values)
            }
        }
    }

    public class Message: NWProtocolMetadata {
        public init(definition: Definition) {
            super.init(nw_framer_protocol_create_message(definition.nw))
        }

        public init(instance: Instance) {
            super.init(nw_framer_message_create(instance.kitObject))
        }

        override internal init(_ nw: nw_protocol_metadata_t) {
            super.init(nw)
        }

        public subscript(key: String) -> Any? {
            get {
                guard let box = nw_framer_message_copy_object_value(nw, key) as? KeptBox<Any> else { return nil }
                return box.value
            }
            set(value) {
                nw_framer_message_set_object_value(nw, key, value.map { KeptBox<Any>($0) })
            }
        }
    }

    public enum StartResult {
        case ready
        case willMarkReady
    }

    public final class Instance: CustomDebugStringConvertible, @unchecked Sendable {
        let kitObject: nw_framer_t

        init(_ kitObject: nw_framer_t) { self.kitObject = kitObject }

        public final var debugDescription: String { "NWProtocolFramer.Instance \(kitObject)" }

        public final func markReady() { nw_framer_mark_ready(kitObject) }

        public final func markFailed(error: NWError?) {
            var code: Int32 = 0
            switch error {
            case .posix(let posix): code = posix.rawValue
            case .dns(let dns): code = Int32(dns)
            case .tls(let status): code = Int32(status)
            default: break
            }
            nw_framer_mark_failed_with_error(kitObject, code)
        }

        public final func parseInput(
            minimumIncompleteLength: Int, maximumLength: Int,
            parse: (_ buffer: UnsafeMutableRawBufferPointer?, _ isComplete: Bool) -> Int
        ) -> Bool {
            withoutActuallyEscaping(parse) { parse in
                nw_framer_parse_input(kitObject, minimumIncompleteLength, maximumLength, nil) { start, count,
                    complete in
                    let buffer = start.map { UnsafeMutableRawBufferPointer(start: $0, count: count) }
                    return parse(buffer, complete)
                }
            }
        }

        public final func deliverInput(data: Data, message: Message, isComplete: Bool) {
            var empty: UInt8 = 0
            data.withUnsafeBytes { bytes in
                withUnsafePointer(to: &empty) { fallback in
                    nw_framer_deliver_input(
                        kitObject, bytes.bindMemory(to: UInt8.self).baseAddress ?? fallback,
                        bytes.count, message.nw, isComplete
                    )
                }
            }
        }

        public final func deliverInputNoCopy(length: Int, message: Message, isComplete: Bool) -> Bool {
            nw_framer_deliver_input_no_copy(kitObject, length, message.nw, isComplete)
        }

        public final func passThroughInput() { nw_framer_pass_through_input(kitObject) }

        public final func parseOutput(
            minimumIncompleteLength: Int, maximumLength: Int,
            parse: (_ buffer: UnsafeMutableRawBufferPointer?, _ isComplete: Bool) -> Int
        ) -> Bool {
            withoutActuallyEscaping(parse) { parse in
                nw_framer_parse_output(kitObject, minimumIncompleteLength, maximumLength, nil) { start, count,
                    complete in
                    let buffer = start.map { UnsafeMutableRawBufferPointer(start: $0, count: count) }
                    return parse(buffer, complete)
                }
            }
        }

        public final func writeOutput(data: Data) {
            var empty: UInt8 = 0
            data.withUnsafeBytes { bytes in
                withUnsafePointer(to: &empty) { fallback in
                    nw_framer_write_output(
                        kitObject, bytes.bindMemory(to: UInt8.self).baseAddress ?? fallback, bytes.count
                    )
                }
            }
        }

        @usableFromInline
        final internal func writeOutput(discontiguousData: DispatchData) {
            nw_framer_write_output_data(kitObject, discontiguousData as __DispatchData)
        }

        @inlinable public final func writeOutput<Output>(data: Output) where Output: DataProtocol {
            if let dispatchData = data as? DispatchData {
                writeOutput(discontiguousData: dispatchData)
            } else if let data = data as? Data {
                writeOutput(data: data)
            } else {
                writeOutput(data: Data(data))
            }
        }

        public final func writeOutputNoCopy(length: Int) throws {
            if !nw_framer_write_output_no_copy(kitObject, length) { throw NWError.posix(.ENOBUFS) }
        }

        public final func passThroughOutput() { nw_framer_pass_through_output(kitObject) }

        public enum WakeupTime {
            case milliseconds(UInt64)
            case forever
        }

        public final func scheduleWakeup(wakeupTime: WakeupTime) {
            switch wakeupTime {
            case .milliseconds(let count): nw_framer_schedule_wakeup(kitObject, count)
            case .forever: nw_framer_schedule_wakeup(kitObject, UInt64.max)
            }
        }

        public final func async(execute: @escaping () -> Void) {
            nw_framer_async(kitObject, execute)
        }

        public final var remote: NWEndpoint? { NWEndpoint(nw_framer_copy_remote_endpoint(kitObject)) }

        public final var local: NWEndpoint? { NWEndpoint(nw_framer_copy_local_endpoint(kitObject)) }

        public final var parameters: NWParameters? { NWParameters.wrapping(nw_framer_copy_parameters(kitObject)) }

        public final var options: Options { Options(nw_framer_copy_options(kitObject)) }

        public final func prependApplicationProtocol(options: NWProtocolOptions) throws {
            if !nw_framer_prepend_application_protocol(kitObject, options.nw) { throw NWError.posix(.EINVAL) }
        }

        public final func prependApplicationProtocolIgnoringReady(options: NWProtocolOptions) throws {
            // Adding before markReady is what the plain call allows as well.
            try prependApplicationProtocol(options: options)
        }
    }
}

public protocol NWProtocolFramerImplementation: AnyObject {
    static var label: String { get }

    init(framer: NWProtocolFramer.Instance)

    func start(framer: NWProtocolFramer.Instance) -> NWProtocolFramer.StartResult

    func handleInput(framer: NWProtocolFramer.Instance) -> Int

    func handleOutput(
        framer: NWProtocolFramer.Instance, message: NWProtocolFramer.Message, messageLength: Int, isComplete: Bool
    )

    func wakeup(framer: NWProtocolFramer.Instance)

    func stop(framer: NWProtocolFramer.Instance) -> Bool

    func cleanup(framer: NWProtocolFramer.Instance)
}
