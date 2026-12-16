import Foundation

/// `vendetta://pair?url=wss://…&code=…`, as printed by `vendetta app pair`.
public struct PairingLink: Equatable, Sendable {
    public var url: URL
    public var code: String

    init?(kit pairing: Pairing?) {
        guard let pairing, let url = URL(string: pairing.url) else { return nil }
        self.url = url
        code = pairing.code
    }

    public init?(_ text: String) {
        self.init(kit: linkPairingLink(text: text, loopbackPlain: Self.loopbackPlainText))
    }

    public init?(server: String, code: String) {
        self.init(kit: linkPairing(server: server, code: code, loopbackPlain: Self.loopbackPlainText))
    }

    /// Whether a plain `ws://` server on this device's loopback is accepted, for a
    /// simulator against a worker on the same host. Off unless a DEBUG app
    /// turns it on at launch; Release never does.
    nonisolated(unsafe) public static var loopbackPlainText = false

    /// Only private `wss://` endpoints are accepted, and `ws://` to loopback
    /// when `loopbackPlainText` is on.
    public static func server(_ text: String) -> URL? {
        linkServerUrl(text: text, loopbackPlain: loopbackPlainText).flatMap(URL.init(string:))
    }

    public static func normalize(_ code: String) -> String {
        linkNormalizeCode(code: code)
    }

    /// What the owner entered by hand: a whole pairing link in the code field
    /// (it carries its server), else the code with the server typed under
    /// "Another server", else with the server this device last used.
    public static func entered(code: String, server: String, last: URL?) -> PairingLink? {
        PairingLink(kit: linkEnteredPairing(code: code, server: server, last: last?.absoluteString, loopbackPlain: loopbackPlainText))
    }
}
