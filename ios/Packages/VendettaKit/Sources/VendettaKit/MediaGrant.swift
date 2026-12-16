import Foundation

/// What `media` answered for a video: a URL to stream it from, or why not.
public enum MediaGrant: Equatable, Sendable {
    case url(URL, expires: Date)
    /// Removed from Vendetta's store: it never comes back.
    case gone(String)
    case refused(String)

    public var url: URL? {
        if case .url(let url, _) = self { return url }
        return nil
    }

    /// As the kit's `media.rs` holds it.
    public init(_ grant: StreamGrant) {
        switch grant {
        case .url(let url, let expires):
            if let url = URL(string: url) {
                self = .url(url, expires: Date(timeIntervalSince1970: Double(expires) / 1000))
            } else {
                self = .refused("This video can't be played.")
            }
        case .gone(let message): self = .gone(message)
        case .refused(let message): self = .refused(message)
        }
    }

    public var kit: StreamGrant {
        switch self {
        case .url(let url, let expires): .url(url: url.absoluteString, expires: Int64((expires.timeIntervalSince1970 * 1000).rounded()))
        case .gone(let message): .gone(message: message)
        case .refused(let message): .refused(message: message)
        }
    }

    /// A `media_result` frame: its request and grant, with `url` resolved
    /// against the endpoint the app is paired with.
    public static func parse(_ frame: JSON, endpoint: URL?) -> (request: String, grant: MediaGrant)? {
        guard frame["type"] == "media_result" else { return nil }
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        guard let result = mediaParseResult(frame: frame.serialized(), endpoint: endpoint?.absoluteString, nowMs: now) else { return nil }
        return (result.request, MediaGrant(result.grant))
    }

    /// A path on the endpoint's origin: `wss://` as `https://`, `ws://` as `http://`.
    public static func resolve(_ path: String, endpoint: URL?) -> URL? {
        mediaResolve(path: path, endpoint: endpoint?.absoluteString).flatMap(URL.init(string:))
    }
}

/// The videos kept on this device, one whole copy per blob: what stays
/// under the cap, and what counts as whole.
public enum VideoKeeping {
    public struct Copy: Equatable, Sendable {
        public var id: String
        public var bytes: Int64
        public var used: Date

        public init(id: String, bytes: Int64, used: Date) {
            self.id = id
            self.bytes = bytes
            self.used = used
        }
    }

    /// At most this much is kept.
    public static let cap: Int64 = mediaKeptCap()

    /// The copies to drop so the rest fit under `cap`: the least recently
    /// used first, never one in `keep` (just kept, or being played).
    public static func evictions(_ copies: [Copy], cap: Int64 = cap, keep: Set<String> = []) -> [String] {
        mediaEvictions(
            copies: copies.map { KitKeptCopy(id: $0.id, bytes: $0.bytes, usedMs: Int64($0.used.timeIntervalSince1970 * 1000)) },
            cap: cap, keep: Array(keep))
    }

    /// A download is kept only when it is as long as the blob says.
    public static func whole(bytes: Int64, size: Int) -> Bool { mediaWhole(bytes: bytes, size: Int64(size)) }

    /// What to do with an answer to a request for the bytes from `offset` on:
    /// `206` from exactly `offset` appends, `200` with the whole file restarts,
    /// anything else is refused.
    public typealias Answer = RangeAnswer

    public static func answer(status: Int, contentRange: String?, offset: Int64) -> Answer {
        mediaRangeAnswer(status: UInt16(clamping: status), contentRange: contentRange, offset: offset)
    }

    /// Failed tries in a row, none of them adding a byte, after which a
    /// download stops; what it has stays for the next play to go on from.
    public static let tries = Int(mediaDownloadTries())

    /// How long to wait before the next try after `failures` in a row.
    public static func backoff(_ failures: Int) -> Double { mediaBackoff(failures: UInt32(clamping: failures)) }
}
