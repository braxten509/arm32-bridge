// Reading web addresses out of text, with rules for parts that must be there and values for parts that are missing.
//
// Used by: `URL(_:strategy:)`, searches with `Regex`, `URL.FormatStyle`. Uses: `URLComponents`.
// Main parts, in order: `ParseStrategy`, the rule for one part, the changed copies, reading, and use inside a search.

extension URL {
    /// Reads an address from text.
    public struct ParseStrategy : Codable, Hashable, Sendable {
        var scheme: ComponentParseStrategy<String>
        var user: ComponentParseStrategy<String>
        var password: ComponentParseStrategy<String>
        var host: ComponentParseStrategy<String>
        var port: ComponentParseStrategy<Int>
        var path: ComponentParseStrategy<String>
        var query: ComponentParseStrategy<String>
        var fragment: ComponentParseStrategy<String>

        public init(
            scheme: ComponentParseStrategy<String> = .required, user: ComponentParseStrategy<String> = .optional,
            password: ComponentParseStrategy<String> = .optional, host: ComponentParseStrategy<String> = .required,
            port: ComponentParseStrategy<Int> = .optional, path: ComponentParseStrategy<String> = .optional,
            query: ComponentParseStrategy<String> = .optional, fragment: ComponentParseStrategy<String> = .optional
        ) {
            self.scheme = scheme
            self.user = user
            self.password = password
            self.host = host
            self.port = port
            self.path = path
            self.query = query
            self.fragment = fragment
        }
    }
}

extension URL.ParseStrategy {
    /// What happens when a part is missing.
    public enum ComponentParseStrategy<Component> : Codable, Hashable, CustomStringConvertible, Sendable
    where Component : Codable, Component : Hashable, Component : Sendable {
        case required
        case optional
        case defaultValue(Component)

        public var description: String {
            switch self {
            case .required: "required"
            case .optional: "optional"
            // Apple leaves this text without its closing mark.
            case .defaultValue(let value): "assumeValueIfMissing(\(value)"
            }
        }

        /// The value to use, or nothing when a needed part is missing.
        fileprivate func value(_ found: Component?) -> Component?? {
            switch self {
            case .required: found.map { .some($0) }
            case .optional: .some(found)
            case .defaultValue(let value): .some(found ?? value)
            }
        }
    }

    private func with<Value>(_ part: WritableKeyPath<Self, Value>, _ value: Value) -> Self {
        var strategy = self
        strategy[keyPath: part] = value
        return strategy
    }

    public func scheme(_ strategy: ComponentParseStrategy<String> = .required) -> Self { with(\.scheme, strategy) }
    public func user(_ strategy: ComponentParseStrategy<String> = .optional) -> Self { with(\.user, strategy) }
    public func password(_ strategy: ComponentParseStrategy<String> = .optional) -> Self { with(\.password, strategy) }
    public func host(_ strategy: ComponentParseStrategy<String> = .required) -> Self { with(\.host, strategy) }
    public func port(_ strategy: ComponentParseStrategy<Int> = .optional) -> Self { with(\.port, strategy) }
    public func path(_ strategy: ComponentParseStrategy<String> = .optional) -> Self { with(\.path, strategy) }
    public func query(_ strategy: ComponentParseStrategy<String> = .optional) -> Self { with(\.query, strategy) }
    public func fragment(_ strategy: ComponentParseStrategy<String> = .optional) -> Self { with(\.fragment, strategy) }

    /// The address at the start of a text, and where it ends.
    fileprivate func read(_ text: Substring) -> (upperBound: String.Index, output: URL)? {
        let end = text.unicodeScalars.firstIndex { $0.properties.isWhitespace || $0.value < 32 }
        let written = String(text[..<(end ?? text.endIndex)])
        guard var parts = URLComponents(string: written, encodingInvalidCharacters: true) else { return nil }
        guard let scheme = scheme.value(parts.scheme), let user = user.value(parts.percentEncodedUser),
            let password = password.value(parts.percentEncodedPassword),
            let host = host.value(
                parts.percentEncodedHost.flatMap { $0.isEmpty ? nil : $0 }
            ), let port = port.value(parts.port),
            let path = path.value(parts.percentEncodedPath.isEmpty ? nil : parts.percentEncodedPath),
            let query = query.value(parts.percentEncodedQuery), let fragment = fragment.value(
                parts.percentEncodedFragment
            )
        else { return nil }
        if parts.scheme == nil, let scheme { parts.scheme = scheme }
        if parts.percentEncodedHost?.isEmpty ?? true, let host { parts.percentEncodedHost = host }
        if parts.percentEncodedUser == nil, let user { parts.user = user }
        if parts.percentEncodedPassword == nil, let password { parts.password = password }
        if parts.port == nil, let port { parts.port = port }
        if parts.percentEncodedPath.isEmpty, let path { parts.path = path }
        if parts.percentEncodedQuery == nil, let query { parts.query = query }
        if parts.percentEncodedFragment == nil, let fragment { parts.fragment = fragment }
        guard let made = parts.url else { return nil }
        return (end ?? text.endIndex, made)
    }
}

extension URL.ParseStrategy : ParseStrategy {
    public func parse(_ value: String) throws -> URL {
        guard let found = read(value[...]) else {
            throw parseError(value, exampleFormattedString: "https://www.example.com")
        }
        return found.output
    }
}

extension ParseStrategy where Self == URL.ParseStrategy {
    public static var url: URL.ParseStrategy { URL.ParseStrategy() }
}

extension URL {
    public init<T>(_ value: T.ParseInput, strategy: T) throws where T : Foundation.ParseStrategy, T.ParseOutput == URL {
        self = try strategy.parse(value)
    }
}

extension URL.ParseStrategy : CustomConsumingRegexComponent {
    public typealias RegexOutput = URL

    public func consuming(
        _ input: String, startingAt index: String.Index, in bounds: Range<String.Index>
    ) throws -> (upperBound: String.Index, output: URL)? {
        index < bounds.upperBound ? read(input[index..<bounds.upperBound]) : nil
    }
}

extension RegexComponent where Self == URL.ParseStrategy {
    /// Finds addresses in a text.
    public static func url(
        scheme: URL.ParseStrategy.ComponentParseStrategy<String> = .required,
        user: URL.ParseStrategy.ComponentParseStrategy<String> = .optional,
        password: URL.ParseStrategy.ComponentParseStrategy<String> = .optional,
        host: URL.ParseStrategy.ComponentParseStrategy<String> = .required,
        port: URL.ParseStrategy.ComponentParseStrategy<Int> = .optional,
        path: URL.ParseStrategy.ComponentParseStrategy<String> = .optional,
        query: URL.ParseStrategy.ComponentParseStrategy<String> = .optional,
        fragment: URL.ParseStrategy.ComponentParseStrategy<String> = .optional
    ) -> URL.ParseStrategy {
        URL.ParseStrategy(
            scheme: scheme, user: user, password: password, host: host, port: port, path: path, query: query,
            fragment: fragment
        )
    }
}
