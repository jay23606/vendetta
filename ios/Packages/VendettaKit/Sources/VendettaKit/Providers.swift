import Foundation

/// The fixed icon symbols every app draws; any other is drawn as `box`.
public enum ProviderSymbol: String, CaseIterable, Sendable {
    case code, git, cloud, key, mic, sparkles, server, person, crown, box

    public init(_ name: String?) {
        self = name.flatMap(Self.init(rawValue:)) ?? .box
    }

    /// The SF Symbol drawn for it.
    public var systemName: String {
        switch self {
        case .code: "chevron.left.forwardslash.chevron.right"
        case .git: "arrow.triangle.branch"
        case .cloud: "cloud"
        case .key: "key"
        case .mic: "mic"
        case .sparkles: "sparkles"
        case .server: "server.rack"
        case .person: "person"
        case .crown: "crown"
        case .box: "shippingbox"
        }
    }
}
