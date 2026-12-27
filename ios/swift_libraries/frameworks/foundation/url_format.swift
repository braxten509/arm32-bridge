// Web addresses as text for people: which parts are shown, and when.
//
// Used by: `URL.formatted()`, programs and the toolkit's `Text`. Uses: `URLComponents`, `URL.ParseStrategy`.
// Main parts, in order: `FormatStyle`, `Component`, the rules for a part and for the server's name, the changed copies,
// `format`.

internal import _FoundationICU

extension URL {
    /// Turns an address into text, with each part shown or left out by its own rule.
    public struct FormatStyle : Codable, Hashable, Sendable {
        var scheme: ComponentDisplayOption
        var user: ComponentDisplayOption
        var password: ComponentDisplayOption
        var host: HostDisplayOption
        var port: ComponentDisplayOption
        var path: ComponentDisplayOption
        var query: ComponentDisplayOption
        var fragment: ComponentDisplayOption

        public init(
            scheme: ComponentDisplayOption = .always, user: ComponentDisplayOption = .never,
            password: ComponentDisplayOption = .never,
            host: HostDisplayOption = .always, port: ComponentDisplayOption = .omitIfHTTPFamily,
            path: ComponentDisplayOption = .always,
            query: ComponentDisplayOption = .never, fragment: ComponentDisplayOption = .never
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

extension URL.FormatStyle {
    /// A part of an address.
    public enum Component : Int, Codable, Hashable, Sendable, CustomStringConvertible {
        case scheme = 1
        case user = 2
        case password = 4
        case host = 8
        case port = 16
        case path = 32
        case query = 64
        case fragment = 128

        public var description: String {
            switch self {
            case .scheme: "scheme"
            case .user: "username"
            case .password: "password"
            case .host: "host"
            case .port: "port"
            case .path: "path"
            case .query: "query"
            case .fragment: "fragment"
            }
        }
    }

    /// A rule that holds when one part of the address is one of some texts.
    struct Condition : Codable, Hashable, Sendable, CustomStringConvertible {
        var component: Component
        var requirements: Set<String>

        static var isWeb: Condition { Condition(component: .scheme, requirements: ["http", "https"]) }

        var description: String { "if \(component) matches \(requirements)" }

        func holds(for parts: URLComponents) -> Bool {
            let text: String? = switch component {
            case .scheme: parts.scheme
            case .user: parts.user
            case .password: parts.password
            case .host: parts.shownHost
            case .port: parts.port.map { String($0) }
            case .path: parts.path.count > 1 && parts.path.hasSuffix("/") ? String(parts.path.dropLast()) : parts.path
            case .query: parts.query
            case .fragment: parts.fragment
            }
            return text.map { requirements.contains($0) } ?? false
        }
    }

    /// When a part of the address is shown.
    public struct ComponentDisplayOption : Codable, Hashable, CustomStringConvertible, Sendable {
        enum Option : Int, Codable, Hashable, Sendable {
            case omitted
            case displayed
        }

        var option: Option
        var condition: Condition?

        public static var always: Self { Self(option: .displayed) }
        public static var never: Self { Self(option: .omitted) }

        public static func displayWhen(_ component: Component, matches requirements: Set<String>) -> Self {
            Self(option: .displayed, condition: Condition(component: component, requirements: requirements))
        }

        public static func omitWhen(_ component: Component, matches requirements: Set<String>) -> Self {
            Self(option: .omitted, condition: Condition(component: component, requirements: requirements))
        }

        public static var omitIfHTTPFamily: Self { Self(option: .omitted, condition: .isWeb) }

        public var description: String {
            guard let condition else { return option == .displayed ? "always" : "never" }
            return "\(option)(condition: \(condition))"
        }

        func shows(_ parts: URLComponents) -> Bool {
            guard let condition else { return option == .displayed }
            return condition.holds(for: parts) == (option == .displayed)
        }
    }

    /// When the server's name is shown, and how much of it.
    public struct HostDisplayOption : Codable, Hashable, CustomStringConvertible, Sendable {
        enum Option : Codable, Hashable, Sendable {
            case omitted
            case displayed
        }

        var option: Option
        var condition: Condition?
        var omitSpecificSubdomains: Set<String>?
        var omitMultiLevelSubdomains = false

        public static var always: Self { Self(option: .displayed) }
        public static var never: Self { Self(option: .omitted) }

        public static func displayWhen(_ component: Component, matches requirements: Set<String>) -> Self {
            Self(option: .displayed, condition: Condition(component: component, requirements: requirements))
        }

        public static func omitWhen(_ component: Component, matches requirements: Set<String>) -> Self {
            Self(option: .omitted, condition: Condition(component: component, requirements: requirements))
        }

        public static var omitIfHTTPFamily: Self { Self(option: .omitted, condition: .isWeb) }

        /// Leaves out some first names, like `www`, and with `omitMultiLevelSubdomains` all but one name before the
        /// domain.
        public static func omitSpecificSubdomains(
            _ subdomainsToOmit: Set<String> = Set(), includeMultiLevelSubdomains omitMultiLevelSubdomains: Bool = false
        ) -> Self {
            Self(
                option: .displayed,
                omitSpecificSubdomains: subdomainsToOmit,
                omitMultiLevelSubdomains: omitMultiLevelSubdomains
            )
        }

        public static func omitSpecificSubdomains(
            _ subdomainsToOmit: Set<String> = Set(), includeMultiLevelSubdomains omitMultiLevelSubdomains: Bool = false,
            when component: Component, matches requirements: Set<String>
        ) -> Self {
            Self(
                option: .displayed, condition: Condition(component: component, requirements: requirements),
                omitSpecificSubdomains: subdomainsToOmit, omitMultiLevelSubdomains: omitMultiLevelSubdomains)
        }

        public var description: String {
            let rule = condition.map { "\($0)" }
            if option == .omitted { return rule.map { "omitted(condition: \($0))" } ?? "never" }
            // Apple leaves this text without its closing mark.
            return "displayed(omitMultiLevelSubdomains: \(omitMultiLevelSubdomains), "
                + "omitSpecificSubdomains: \(omitSpecificSubdomains ?? []), condition: \(rule ?? "no condition")"
        }

        func shown(_ parts: URLComponents) -> String? {
            guard let host = parts.shownHost else { return nil }
            let holds = condition?.holds(for: parts)
            if option == .omitted { return holds == false ? host : nil }
            // An address in numbers has no names to leave out.
            if host.contains(":") || host.split(separator: ".").allSatisfy({ Int($0) != nil }) {
                return holds ?? true ? host : nil
            }
            let short = shortened(host)
            if holds ?? true { return short }
            // A name that would have been shortened stays whole when the rule doesn't hold; other names are left out.
            return short == host ? nil : host
        }

        private func shortened(_ host: String) -> String {
            guard let left = omitSpecificSubdomains else { return host }
            var names = host.split(separator: ".", omittingEmptySubsequences: false)
            if omitMultiLevelSubdomains {
                let kept = (Self.endsInTwoParts(names) ? 3 : 2) + 1
                if names.count > kept { names.removeFirst(names.count - kept) }
            }
            if names.count > 2, left.contains(String(names[0])) { names.removeFirst() }
            return names.joined(separator: ".")
        }

        /// Whether a name ends like `co.uk`, where the last two parts together are given out by the country.
        private static func endsInTwoParts(_ names: [Substring]) -> Bool {
            guard names.count > 2, names[names.count - 1].count == 2 else { return false }
            return [
                "ac",
                "co",
                "com",
                "edu",
                "go",
                "gob",
                "gov",
                "gouv",
                "mil",
                "ne",
                "net",
                "or",
                "org",
                "plc",
                "ltd",
                "nhs",
                "sch",
                "asn",
                "id"
            ]
                .contains(names[names.count - 2].lowercased())
        }
    }

    // MARK: Changed copies

    private func with<Value>(_ part: WritableKeyPath<Self, Value>, _ value: Value) -> Self {
        var style = self
        style[keyPath: part] = value
        return style
    }

    public func scheme(_ strategy: ComponentDisplayOption = .always) -> Self { with(\.scheme, strategy) }
    public func user(_ strategy: ComponentDisplayOption = .never) -> Self { with(\.user, strategy) }
    public func password(_ strategy: ComponentDisplayOption = .never) -> Self { with(\.password, strategy) }
    public func host(_ strategy: HostDisplayOption = .always) -> Self { with(\.host, strategy) }
    public func port(_ strategy: ComponentDisplayOption = .omitIfHTTPFamily) -> Self { with(\.port, strategy) }
    public func path(_ strategy: ComponentDisplayOption = .always) -> Self { with(\.path, strategy) }
    public func query(_ strategy: ComponentDisplayOption = .never) -> Self { with(\.query, strategy) }
    public func fragment(_ strategy: ComponentDisplayOption = .never) -> Self { with(\.fragment, strategy) }
}

extension URL.FormatStyle : ParseableFormatStyle {
    /// Reads the text again. Parts that are always shown must be there.
    public var parseStrategy: URL.ParseStrategy {
        func needed<Value>(
            _ part: ComponentDisplayOption, _ kind: Value.Type
        ) -> URL.ParseStrategy.ComponentParseStrategy<Value> {
            part == .always ? .required : .optional
        }
        return URL.ParseStrategy(
            scheme: needed(scheme, String.self), user: needed(user, String.self),
            password: needed(password, String.self),
            host: host == .always ? .required : .optional, port: needed(port, Int.self),
            path: needed(path, String.self),
            query: needed(query, String.self), fragment: needed(fragment, String.self))
    }
}

extension URL.FormatStyle : FormatStyle {
    public func format(_ value: URL) -> String {
        guard let parts = URLComponents(url: value, resolvingAgainstBaseURL: true) else { return value.absoluteString }
        var server = ""
        if user.shows(parts), let name = parts.user { server += name }
        if password.shows(parts), let secret = parts.password { server += ":" + secret }
        if !server.isEmpty { server += "@" }
        server += host.shown(parts) ?? ""
        if port.shows(parts), let number = parts.port { server += ":\(number)" }
        var text = ""
        if scheme.shows(parts), let name = parts.scheme { text = name + (server.isEmpty ? ":" : "://") }
        text += server
        if path.shows(parts) {
            var place = parts.path
            if place.hasSuffix("/"), !(query.shows(parts) && parts.query != nil) { place.removeLast() }
            text += place
        }
        if query.shows(parts), let asked = parts.query { text += "?" + asked }
        if fragment.shows(parts), let spot = parts.fragment { text += "#" + spot }
        return text
    }
}

extension URLComponents {
    /// The server's name in its own letters.
    fileprivate var shownHost: String? {
        guard let host, !host.isEmpty else { return nil }
        return host.contains("xn--") ? IDNAName.shown(host) : host
    }
}

/// Turns the plain letters a server's name is sent with back into its own letters.
private enum IDNAName {
    static func shown(_ host: String) -> String {
        var status = U_ZERO_ERROR
        guard let reader = uidna_openUTS46(UInt32(UIDNA_NONTRANSITIONAL_TO_UNICODE), &status), status.isSuccess else {
            return host
        }
        defer { uidna_close(reader) }
        var info = UIDNAInfo()
        info.size = Int16(MemoryLayout<UIDNAInfo>.size)
        let letters = Array(host.utf16)
        var made = [UInt16](repeating: 0, count: letters.count * 2 + 64)
        let count = uidna_nameToUnicode(reader, letters, Int32(letters.count), &made, Int32(made.count), &info, &status)
        guard status.isSuccess, info.errors == 0, count > 0 else { return host }
        return String(decoding: made[..<Int(count)], as: UTF16.self)
    }
}

extension URL {
    public func formatted<F>(_ format: F) -> F.FormatOutput where F : Foundation.FormatStyle, F.FormatInput == URL {
        format.format(self)
    }

    public func formatted() -> String { FormatStyle().format(self) }
}

extension FormatStyle where Self == URL.FormatStyle {
    public static var url: URL.FormatStyle { URL.FormatStyle() }
}

extension ParseableFormatStyle where Self == URL.FormatStyle {
    public static var url: URL.FormatStyle { URL.FormatStyle() }
}
