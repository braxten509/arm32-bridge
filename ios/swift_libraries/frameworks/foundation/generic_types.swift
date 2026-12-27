// Taking a generic type apart, like `Array<Int>` into `Array` and `Int`, and putting one together again.
//
// Used by: the open source files that save a `Predicate` (they ask for `Type(…).partial`, `genericArguments` and
// `create2`).
// Uses: Swift's published layout of type records (TypeMetadata.rst and MetadataValues.h of the open source compiler)
// and
//   the runtime's call that finds a type by its written name.
// Main parts, in order: `GenericArguments` and `GenericArgument`, `Record` (a type's description), reading the
// arguments, `PartialType`.

typealias GenericArguments = [Type]

/// One argument of a generic type: a type, or several where the type takes any number.
enum GenericArgument : Hashable, Sendable {
    case type(Type)
    case pack([Type])
}

/// What the compiler wrote down about a struct, an enum or a class.
private struct Record : Hashable, @unchecked Sendable {
    enum Kind : UInt32 {
        case type = 16
        case structure = 17
        case choice = 18
    }

    /// One parameter: whether the type's record holds it, and whether it takes any number of types.
    struct Parameter {
        var isHeld: Bool
        var isPack: Bool
    }

    let address: UnsafeRawPointer

    /// The record of a type, for structs, enums and classes.
    init?(_ type: Any.Type) {
        let words = unsafeBitCast(type, to: UnsafePointer<UInt>.self)
        let kind = words[0]
        let isClass = kind == 0 || kind > 0x7FF
        guard isClass || kind == 0x200 || kind == 0x201 || kind == 0x202,
            let found = UnsafeRawPointer(bitPattern: words[isClass ? 8 : 1])
        else { return nil }
        address = found
    }

    init(address: UnsafeRawPointer) { self.address = address }

    private func half(_ offset: Int) -> Int { Int(address.loadUnaligned(fromByteOffset: offset, as: UInt16.self)) }
    private func word(_ offset: Int) -> Int { Int(address.loadUnaligned(fromByteOffset: offset, as: UInt32.self)) }
    private var flags: UInt32 { address.load(as: UInt32.self) }
    private var kind: UInt32 { flags & 0x1F }
    private var isGeneric: Bool { flags & 0x80 != 0 }

    var name: String {
        String(
            cString: (
                address + 8 + Int(address.load(fromByteOffset: 8, as: Int32.self))
            ).assumingMemoryBound(to: CChar.self)
        )
    }

    /// The record of what this one lies inside.
    private var outer: Record? {
        let offset = Int(address.load(fromByteOffset: 4, as: Int32.self))
        guard offset != 0 else { return nil }
        let place = address + 4 + (offset & ~1)
        return Record(address: offset & 1 == 0 ? place : place.load(as: UnsafeRawPointer.self))
    }

    /// Where the list of parameters starts, after the fields each kind of record has.
    private var parametersStart: Int? {
        guard isGeneric else { return nil }
        return switch kind {
        case 1: 8 + 4
        case 16: 44 + 8
        case 17, 18: 28 + 8
        default: nil
        }
    }

    private var parameterCount: Int { parametersStart.map { half($0) } ?? 0 }

    var parameters: [Parameter] {
        guard let start = parametersStart else { return [] }
        return (0..<half(start)).map { index in
            let byte = address.load(fromByteOffset: start + 8 + index, as: UInt8.self)
            return Parameter(isHeld: byte & 0x80 != 0, isPack: byte & 0x3F == 1)
        }
    }

    /// For each pack parameter, in order, which of the saved lengths is its own; and how many lengths are saved.
    var packs: (lengths: Int, places: [Int]) {
        guard let start = parametersStart, half(start + 6) & 1 != 0 else { return (0, []) }
        let packs = start + 8 + (half(start) + 3) / 4 * 4 + half(start + 2) * 12
        let places = (0..<half(packs)).filter { half(packs + 4 + $0 * 8) == 0 }.map { half(packs + 4 + $0 * 8 + 4) }
        return (half(packs + 2), places)
    }

    /// How many parameters each surrounding generic type and this one add, the outermost first.
    var levels: [Int] {
        var totals: [Int] = []
        var record: Record? = self
        while let one = record {
            if one.isGeneric, one.parametersStart != nil { totals.insert(one.parameterCount, at: 0) }
            record = one.outer
        }
        var counts: [Int] = []
        for (index, total) in totals.enumerated() {
            let added = total - (index == 0 ? 0 : totals[index - 1])
            if added > 0 { counts.append(added) }
        }
        return counts
    }

    /// Where a type's record keeps its arguments, counted in words.
    var argumentsStart: Int { kind == 16 ? word(28) - word(32) : 2 }
}

extension Type {
    init(_ value: some Any) { self.init(Swift.type(of: value) as Any.Type) }

    /// The generic type without its arguments.
    var partial: PartialType? {
        guard let record = Record(swiftType), !record.parameters.isEmpty else { return nil }
        return PartialType(record: record)
    }

    /// The arguments that are single types.
    var genericArguments: GenericArguments {
        genericArguments2.flatMap { argument -> [Type] in
            if case .type(let type) = argument { [type] } else { [] }
        }
    }

    var genericArguments2: [GenericArgument] {
        guard let record = Record(swiftType) else { return [] }
        let words = unsafeBitCast(swiftType, to: UnsafePointer<UInt>.self) + record.argumentsStart
        let packs = record.packs
        var place = packs.lengths
        var packIndex = 0
        var found: [GenericArgument] = []
        for parameter in record.parameters where parameter.isHeld {
            if parameter.isPack {
                let count = Int(words[packs.places[packIndex]])
                packIndex += 1
                let list = UnsafePointer<Any.Type>(bitPattern: words[place] & ~1)
                found.append(.pack((0..<count).map { Type(list![$0]) }))
            } else {
                found.append(.type(Type(unsafeBitCast(words[place], to: Any.Type.self))))
            }
            place += 1
        }
        return found
    }
}

@_silgen_name("swift_getTypeByMangledNameInContext")
private func typeByName(
    _ name: UnsafePointer<UInt8>, _ length: Int, context: UnsafeRawPointer?, arguments: UnsafeRawPointer?
) -> Any.Type?

/// A generic type whose arguments aren't chosen yet.
struct PartialType : Hashable, Sendable {
    fileprivate let record: Record

    var name: String { record.name }

    /// The type with these arguments, or nothing when they don't fit its rules.
    func create2(with arguments: [GenericArgument]) -> Type? {
        let parameters = record.parameters
        guard parameters.count == arguments.count, parameters.allSatisfy(\.isHeld) else { return nil }
        let packs = record.packs
        var words = [UInt](repeating: 0, count: packs.lengths)
        var lists: [UnsafeMutablePointer<Any.Type>] = []
        defer { lists.forEach { $0.deallocate() } }
        for (parameter, argument) in zip(parameters, arguments) {
            switch argument {
            case .type(let type):
                guard !parameter.isPack else { return nil }
                words.append(UInt(bitPattern: unsafeBitCast(type.swiftType, to: UnsafeRawPointer.self)))
            case .pack(let types):
                guard parameter.isPack else { return nil }
                let list = UnsafeMutablePointer<Any.Type>.allocate(capacity: max(types.count, 1))
                for (index, type) in types.enumerated() { (list + index).initialize(to: type.swiftType) }
                words[packs.places[lists.count]] = UInt(types.count)
                lists.append(list)
                words.append(UInt(bitPattern: list))
            }
        }
        // The written name: a pointer to this record, then its parameters by number. The runtime fills them in from
        // `words`.
        var name = [UInt8](repeating: 0, count: 5)
        name[0] = 2
        name += Array("y".utf8)
        var parameterIndex = 0
        for (depth, count) in record.levels.enumerated() {
            for index in 0..<count {
                let parameter = Self.written(depth: depth, index: index)
                name += Array((parameters[parameterIndex].isPack ? "\(parameter)\(parameter)Qp_QP" : parameter).utf8)
                parameterIndex += 1
            }
        }
        name += Array("G".utf8)
        let length = name.count
        name += [UInt8](repeating: 0, count: 8 - length % 8 + 8)
        let memory = UnsafeMutableRawPointer.allocate(byteCount: name.count, alignment: 8)
        defer { memory.deallocate() }
        memory.copyMemory(from: name, byteCount: name.count)
        let pointerPlace = name.count - 8
        memory.storeBytes(of: record.address, toByteOffset: pointerPlace, as: UnsafeRawPointer.self)
        memory.storeBytes(of: Int32(pointerPlace - 1), toByteOffset: 1, as: Int32.self)
        let made = words.withUnsafeBytes { words in
            typeByName(
                memory.assumingMemoryBound(to: UInt8.self),
                length,
                context: record.address,
                arguments: words.baseAddress
            )
        }
        return made.map { Type($0) }
    }

    /// How a parameter is written in a type's name.
    private static func written(depth: Int, index: Int) -> String {
        func number(_ value: Int) -> String { value == 0 ? "_" : "\(value - 1)_" }
        if depth > 0 { return "qd" + number(depth - 1) + number(index) }
        return index == 0 ? "x" : "q" + number(index - 1)
    }
}
