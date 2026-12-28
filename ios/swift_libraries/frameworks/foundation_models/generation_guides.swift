// Limits on what a model may write, and schemas made while the app runs.
//
// Used by generable types' guides and by apps that only know their shapes at run time.
// Uses generation schemas.
//
// Main parts, in order: guides and their rules, how rules narrow a schema, then dynamic schemas.

import Foundation

indirect enum GuideRule: Sendable {
    case constant(String)
    case anyOf([String])
    case pattern
    case integerMinimum(Int)
    case integerMaximum(Int)
    case minimum(Double)
    case maximum(Double)
    case minimumCount(Int)
    case maximumCount(Int)
    case element(GuideRule)
    case all([GuideRule])
}

public struct GenerationGuide<Value> {
    let rule: GuideRule

    init(rule: GuideRule) {
        self.rule = rule
    }
}

extension GenerationGuide where Value == String {
    public static func constant(_ value: String) -> GenerationGuide<String> {
        GenerationGuide<String>(rule: .constant(value))
    }

    public static func anyOf(_ values: [String]) -> GenerationGuide<String> {
        GenerationGuide<String>(rule: .anyOf(values))
    }

    public static func pattern<Output>(_ regex: Regex<Output>) -> GenerationGuide<String> {
        GenerationGuide<String>(rule: .pattern)
    }
}

extension GenerationGuide where Value == Int {
    public static func minimum(_ value: Int) -> GenerationGuide<Int> {
        GenerationGuide<Int>(rule: .integerMinimum(value))
    }

    public static func maximum(_ value: Int) -> GenerationGuide<Int> {
        GenerationGuide<Int>(rule: .integerMaximum(value))
    }

    public static func range(_ range: ClosedRange<Int>) -> GenerationGuide<Int> {
        GenerationGuide<Int>(rule: .all([.integerMinimum(range.lowerBound), .integerMaximum(range.upperBound)]))
    }
}

extension GenerationGuide where Value == Float {
    public static func minimum(_ value: Float) -> GenerationGuide<Float> {
        GenerationGuide<Float>(rule: .minimum(Double(value)))
    }

    public static func maximum(_ value: Float) -> GenerationGuide<Float> {
        GenerationGuide<Float>(rule: .maximum(Double(value)))
    }

    public static func range(_ range: ClosedRange<Float>) -> GenerationGuide<Float> {
        GenerationGuide<Float>(rule: .all([.minimum(Double(range.lowerBound)), .maximum(Double(range.upperBound))]))
    }
}

extension GenerationGuide where Value == Decimal {
    public static func minimum(_ value: Decimal) -> GenerationGuide<Decimal> {
        GenerationGuide<Decimal>(rule: .minimum(NSDecimalNumber(decimal: value).doubleValue))
    }

    public static func maximum(_ value: Decimal) -> GenerationGuide<Decimal> {
        GenerationGuide<Decimal>(rule: .maximum(NSDecimalNumber(decimal: value).doubleValue))
    }

    public static func range(_ range: ClosedRange<Decimal>) -> GenerationGuide<Decimal> {
        GenerationGuide<Decimal>(
            rule: .all([
                .minimum(NSDecimalNumber(decimal: range.lowerBound).doubleValue),
                .maximum(NSDecimalNumber(decimal: range.upperBound).doubleValue),
            ]))
    }
}

extension GenerationGuide where Value == Double {
    public static func minimum(_ value: Double) -> GenerationGuide<Double> {
        GenerationGuide<Double>(rule: .minimum(value))
    }

    public static func maximum(_ value: Double) -> GenerationGuide<Double> {
        GenerationGuide<Double>(rule: .maximum(value))
    }

    public static func range(_ range: ClosedRange<Double>) -> GenerationGuide<Double> {
        GenerationGuide<Double>(rule: .all([.minimum(range.lowerBound), .maximum(range.upperBound)]))
    }
}

extension GenerationGuide {
    public static func minimumCount<Element>(_ count: Int) -> GenerationGuide<[Element]> where Value == [Element] {
        GenerationGuide<[Element]>(rule: .minimumCount(count))
    }

    public static func maximumCount<Element>(_ count: Int) -> GenerationGuide<[Element]> where Value == [Element] {
        GenerationGuide<[Element]>(rule: .maximumCount(count))
    }

    public static func count<Element>(_ range: ClosedRange<Int>) -> GenerationGuide<[Element]>
    where Value == [Element] {
        GenerationGuide<[Element]>(rule: .all([.minimumCount(range.lowerBound), .maximumCount(range.upperBound)]))
    }

    public static func count<Element>(_ count: Int) -> GenerationGuide<[Element]> where Value == [Element] {
        GenerationGuide<[Element]>(rule: .all([.minimumCount(count), .maximumCount(count)]))
    }

    public static func element<Element>(_ guide: GenerationGuide<Element>) -> GenerationGuide<[Element]>
    where Value == [Element] {
        GenerationGuide<[Element]>(rule: .element(guide.rule))
    }
}

/// The schema with every rule applied; a rule that does not fit the kind of value changes nothing.
func guided(_ schema: GenerationSchema, _ rules: [GuideRule]) -> GenerationSchema {
    var result = schema
    for rule in rules {
        result.node = narrowed(result.node, rule)
    }
    return result
}

private func narrowed(_ node: SchemaNode, _ rule: GuideRule) -> SchemaNode {
    if case .all(let rules) = rule {
        return rules.reduce(node) { narrowed($0, $1) }
    }
    switch (node, rule) {
    case (.string(_, let pattern), .constant(let value)):
        return .string(choices: [value], pattern: pattern)
    case (.string(_, let pattern), .anyOf(let values)):
        return .string(choices: values, pattern: pattern)
    case (.integer(_, let maximum), .integerMinimum(let value)):
        return .integer(minimum: value, maximum: maximum)
    case (.integer(let minimum, _), .integerMaximum(let value)):
        return .integer(minimum: minimum, maximum: value)
    case (.number(_, let maximum), .minimum(let value)):
        return .number(minimum: value, maximum: maximum)
    case (.number(let minimum, _), .maximum(let value)):
        return .number(minimum: minimum, maximum: value)
    case (.array(let item, _, let maximum), .minimumCount(let count)):
        return .array(item: item, minimum: count, maximum: maximum)
    case (.array(let item, let minimum, _), .maximumCount(let count)):
        return .array(item: item, minimum: minimum, maximum: count)
    case (.array(let item, let minimum, let maximum), .element(let inner)):
        return .array(item: narrowed(item, inner), minimum: minimum, maximum: maximum)
    default:
        return node
    }
}

public struct DynamicGenerationSchema: Sendable {
    var node: SchemaNode
    /// Named types met inside, which the finished schema lists.
    var nested: [String: SchemaNode]

    private init(node: SchemaNode, nested: [String: SchemaNode] = [:]) {
        self.node = node
        self.nested = nested
    }

    public struct Property: Sendable {
        var field: SchemaField
        var nested: [String: SchemaNode]

        public init(
            name: String, description: String? = nil, schema: DynamicGenerationSchema, isOptional: Bool = false
        ) {
            field = SchemaField(name: name, description: description, node: schema.node, isOptional: isOptional)
            nested = schema.nested
        }
    }

    public static var null: DynamicGenerationSchema {
        DynamicGenerationSchema(node: .null)
    }

    public init(name: String, description: String? = nil, properties: [Property]) {
        self.init(
            name: name, description: description, representNilExplicitlyInGeneratedContent: false,
            properties: properties)
    }

    public init(
        name: String, description: String? = nil, representNilExplicitlyInGeneratedContent explicitNil: Bool,
        properties: [Property]
    ) {
        var nested: [String: SchemaNode] = [:]
        for property in properties {
            nested.merge(property.nested) { first, _ in first }
        }
        let fields = properties.map { $0.field }
        self.init(
            node: .object(name: name, description: description, fields: fields, explicitNil: explicitNil),
            nested: nested)
    }

    public init(name: String, description: String? = nil, anyOf choices: [DynamicGenerationSchema]) {
        var nested: [String: SchemaNode] = [:]
        for choice in choices {
            nested.merge(choice.nested) { first, _ in first }
        }
        self.init(
            node: .anyOf(name: name, description: description, choices: choices.map { $0.node }), nested: nested)
    }

    public init(name: String, description: String? = nil, anyOf choices: [String]) {
        self.init(
            node: .anyOf(name: name, description: description, choices: [.string(choices: choices, pattern: nil)]))
    }

    public init(arrayOf itemSchema: DynamicGenerationSchema, minimumElements: Int? = nil, maximumElements: Int? = nil) {
        self.init(
            node: .array(item: itemSchema.node, minimum: minimumElements, maximum: maximumElements),
            nested: itemSchema.nested)
    }

    public init<Value>(type: Value.Type, guides: [GenerationGuide<Value>] = []) where Value: Generable {
        let schema = guided(Value.generationSchema, guides.map { $0.rule })
        self.init(node: schema.node, nested: schema.definitions)
    }

    public init(referenceTo name: String) {
        self.init(node: .reference(name))
    }
}
