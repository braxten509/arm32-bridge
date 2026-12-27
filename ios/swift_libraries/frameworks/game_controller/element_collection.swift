// A controller's parts as a Swift collection, looked up by name.
//
// Used by games that read a physical input state.
// Uses the Objective-C element collection, reached by its method names.
//
// Main parts, in order: the Objective-C calls, the collection, lookups by name, and the input states.

import Foundation

@objc private protocol ElementCollectionCalls {
    func elementEnumerator() -> NSEnumerator?
    @objc(objectForKeyedSubscript:) func element(named name: NSString) -> AnyObject?
}

public struct GCPhysicalInputElementCollection<T>: Collection where T: GCPhysicalInputElement {
    public typealias Element = T

    private let base: AnyObject
    private let members: [T]

    init(_ base: AnyObject) {
        self.base = base
        var found: [T] = []
        let calls = unsafeBitCast(base, to: (any ElementCollectionCalls).self)
        if let enumerator = calls.elementEnumerator() {
            while let next = enumerator.nextObject() {
                if let element = next as? T {
                    found.append(element)
                }
            }
        }
        members = found
    }

    public subscript(elementName: String) -> T? {
        let calls = unsafeBitCast(base, to: (any ElementCollectionCalls).self)
        return calls.element(named: elementName as NSString) as? T
    }

    public struct Index: Comparable {
        let place: Int

        public static func == (lhs: Index, rhs: Index) -> Bool { lhs.place == rhs.place }
        public static func < (lhs: Index, rhs: Index) -> Bool { lhs.place < rhs.place }
    }

    public subscript(position: Index) -> Element { members[position.place] }

    public var startIndex: Index { Index(place: 0) }
    public var endIndex: Index { Index(place: members.count) }

    public func index(after i: Index) -> Index { Index(place: i.place + 1) }
}

extension GCPhysicalInputElementCollection where T == any GCPhysicalInputElement {
    public subscript(elementName: GCPhysicalInputElementName) -> T? { self[elementName.rawValue] }
}

extension GCPhysicalInputElementCollection where T == any GCButtonElement {
    public subscript(elementName: GCButtonElementName) -> T? { self[elementName.rawValue] }
}

extension GCPhysicalInputElementCollection where T == any GCAxisElement {
    public subscript(elementName: GCAxisElementName) -> T? { self[elementName.rawValue] }
}

extension GCPhysicalInputElementCollection where T == any GCSwitchElement {
    public subscript(elementName: GCSwitchElementName) -> T? { self[elementName.rawValue] }
}

extension GCPhysicalInputElementCollection where T == any GCDirectionPadElement {
    public subscript(elementName: GCDirectionPadElementName) -> T? { self[elementName.rawValue] }
}

extension GCPhysicalInputElementCollection {
    public subscript<Name: GCPhysicalInputElementTypedName>(elementName: Name) -> Name.PhysicalInputElement? {
        self[elementName.rawValue] as? Name.PhysicalInputElement
    }

    public subscript<Name>(elementName: Name) -> (any GCPhysicalInputElement)?
    where T == any GCPhysicalInputElement, Name: GCPhysicalInputElementTypedName {
        self[elementName.rawValue]
    }
}

extension GCDevicePhysicalInputState {
    public var elements: GCPhysicalInputElementCollection<any GCPhysicalInputElement> {
        GCPhysicalInputElementCollection(__elements as AnyObject)
    }

    public var buttons: GCPhysicalInputElementCollection<any GCButtonElement> {
        GCPhysicalInputElementCollection(__buttons as AnyObject)
    }

    public var axes: GCPhysicalInputElementCollection<any GCAxisElement> {
        GCPhysicalInputElementCollection(__axes as AnyObject)
    }

    public var switches: GCPhysicalInputElementCollection<any GCSwitchElement> {
        GCPhysicalInputElementCollection(__switches as AnyObject)
    }

    public var dpads: GCPhysicalInputElementCollection<any GCDirectionPadElement> {
        GCPhysicalInputElementCollection(__dpads as AnyObject)
    }
}

extension GCDevicePhysicalInputStateDiff {
    @_transparent @_disfavoredOverload public func changedElements() -> NSEnumerator? {
        return __changedElements()
    }

    @available(iOS 16.0, *)
    @backDeployed(before: iOS 17.0)
    @inlinable public func changedElements() -> (some Sequence<any GCPhysicalInputElement>)? {
        return __changedElements()?.lazy.compactMap { $0 as? any GCPhysicalInputElement }
    }
}
